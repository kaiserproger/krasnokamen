"""ProbeSteps.wait: an idle client's state-event expiry is not a scenario failure."""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from .backends.probe_steps import ObservationDeadlineExpired, ProbeSteps
from .mcp import McpClient, McpToolRefusal

EXPIRED = 'minecraft_wait_for_state_change failed: {"code": "client state event did not arrive", "retryable": false, "stage": "automation"}'


class IdleClient:
    """Reports the same state until `flip_after` observations, then the awaited one.

    Every state-change wait expires, as it does for a dead player on a death screen.
    """

    def __init__(self, flip_after: int | None, wait_error: str = EXPIRED) -> None:
        self.flip_after = flip_after
        self.wait_error = wait_error
        self.observations = 0
        self.waits = 0

    def call_tool(self, name: str, arguments: dict) -> dict:
        if name == "minecraft_observe":
            self.observations += 1
            done = self.flip_after is not None and self.observations > self.flip_after
            return {"state_version": 7, "in_play": True, "ready": done}
        assert name == "minecraft_wait_for_state_change"
        self.waits += 1
        raise RuntimeError(self.wait_error)


class ProbeStepsWaitTests(unittest.TestCase):
    def steps(self, client: IdleClient, timeout: float = 5.0) -> ProbeSteps:
        return ProbeSteps(client, Path(tempfile.mkdtemp()), timeout, "idle-client")

    def test_expired_state_wait_resamples_and_sees_the_later_change(self) -> None:
        client = IdleClient(flip_after=2)
        state = self.steps(client).wait(lambda s: s["ready"], "ready")
        self.assertTrue(state["ready"])
        self.assertEqual(client.waits, 2)

    def test_never_true_predicate_times_out_naming_the_label_not_the_transport(self) -> None:
        client = IdleClient(flip_after=None)
        steps = self.steps(client)
        with self.assertRaisesRegex(ObservationDeadlineExpired, "timed out waiting for never_ready"):
            steps.wait(lambda s: s["ready"], "never_ready", timeout_seconds=0.3)
        self.assertFalse(steps.report["assertions"]["never_ready"])

    def test_scenario_deadline_ends_an_idle_wait_as_a_timeout(self) -> None:
        steps = self.steps(IdleClient(flip_after=None), timeout=0.3)
        with self.assertRaisesRegex(TimeoutError, "idle-client deadline expired") as caught:
            steps.wait(lambda s: s["ready"], "ready")
        self.assertNotIsInstance(caught.exception, ObservationDeadlineExpired)
        self.assertNotIn("ready", steps.report["assertions"])

    def test_scenario_timeout_takes_precedence_when_both_deadlines_elapsed(self) -> None:
        now = 100.0

        class Client(IdleClient):
            def call_tool(self, name: str, arguments: dict) -> dict:
                nonlocal now
                if name == "minecraft_wait_for_state_change":
                    now += 3.0  # The event wait returned after both the 1 s and 2 s deadlines.
                return super().call_tool(name, arguments)

        with patch("tools.harness.backends.probe_steps.time.monotonic", new=lambda: now):
            steps = self.steps(Client(flip_after=None), timeout=1.0)
            with self.assertRaises(TimeoutError) as caught:
                steps.wait(lambda s: s["ready"], "menu_open", timeout_seconds=2.0)
        self.assertNotIn("menu_open", steps.report["assertions"])
        self.assertEqual(str(caught.exception), "idle-client deadline expired")
        self.assertFalse(hasattr(caught.exception, "failure_phase"))

    def test_transport_timeout_does_not_record_a_failed_observation(self) -> None:
        transport_timeout = TimeoutError("timed out reading the MCP response")

        class Client(IdleClient):
            def call_tool(self, name: str, arguments: dict) -> dict:
                if name == "minecraft_wait_for_state_change":
                    raise transport_timeout
                return super().call_tool(name, arguments)

        steps = self.steps(Client(flip_after=None))
        with self.assertRaises(TimeoutError) as caught:
            steps.wait(lambda s: s["ready"], "menu_open", timeout_seconds=3)
        self.assertIs(caught.exception, transport_timeout)
        self.assertNotIn("menu_open", steps.report["assertions"])
        self.assertFalse(hasattr(caught.exception, "failure_phase"))

    def test_other_state_wait_errors_stay_fatal(self) -> None:
        client = IdleClient(flip_after=None, wait_error="minecraft_wait_for_state_change failed: connection lost")
        with self.assertRaisesRegex(RuntimeError, "connection lost"):
            self.steps(client).wait(lambda s: s["ready"], "ready")


class ProbeStepsCallCheckedTests(unittest.TestCase):
    """TEST-NATIVE-F1: a refused automation key is an assertion, not an unlabelled abort."""

    F1_REFUSAL = "unsupported ordinary key key.keyboard.f1"

    def steps(self, *, reply=None, error=None) -> ProbeSteps:
        client = McpClient("http://127.0.0.1:0", "")
        self.enterContext(patch.object(client, "_request", return_value=reply, side_effect=error))
        artifact = Path(self.enterContext(tempfile.TemporaryDirectory()))
        return ProbeSteps(client, artifact, 5.0, "native-v2-input-camera")

    def checked_press(self, steps: ProbeSteps) -> None:
        steps.call_checked("minecraft_press_inputs", {"keys": ["key.keyboard.f1"]}, "f1_automation_key_accepted",
                           refusal_code=self.F1_REFUSAL)

    def test_accepted_call_records_the_assertion_true(self) -> None:
        steps = self.steps(reply={"structuredContent": {"ok": True}})
        self.checked_press(steps)
        self.assertTrue(steps.report["assertions"]["f1_automation_key_accepted"])

    def test_refused_call_records_the_assertion_false_and_names_it(self) -> None:
        steps = self.steps(reply={"isError": True, "structuredContent": {"code": self.F1_REFUSAL}})
        with self.assertRaisesRegex(RuntimeError,
                                    "native-v2-input-camera assertion failed: f1_automation_key_accepted"):
            self.checked_press(steps)
        self.assertFalse(steps.report["assertions"]["f1_automation_key_accepted"])
        self.assertIn("unsupported ordinary key key.keyboard.f1", steps.transcript[-1].get("error", ""))

    def test_infrastructure_failure_does_not_record_checked_call_refusal(self) -> None:
        timeout = TimeoutError("timed out reading the MCP response")
        cases = (({"error": timeout}, TimeoutError, str(timeout)),
                 ({"reply": {}}, RuntimeError, "minecraft_press_inputs response omitted structuredContent"))
        for request, exception_type, message in cases:
            with self.subTest(message=message):
                steps = self.steps(**request)
                label = "f1_automation_key_accepted"
                with self.assertRaises((RuntimeError, TimeoutError)) as caught:
                    self.checked_press(steps)
                self.assertNotIn(label, steps.report["assertions"])
                self.assertIs(type(caught.exception), exception_type)
                self.assertEqual(str(caught.exception), message)
                self.assertFalse(hasattr(caught.exception, "failure_phase"))

    def test_operational_replies_do_not_record_checked_call_refusal(self) -> None:
        for code in ("command_queue_full", "owner_result_unknown", "controller_busy"):
            with self.subTest(code=code):
                payload = {"code": code, "stage": "automation", "retryable": False}
                steps = self.steps(reply={"isError": True, "structuredContent": payload})
                with self.assertRaises(RuntimeError) as caught:
                    self.checked_press(steps)
                self.assertNotIn("f1_automation_key_accepted", steps.report["assertions"])
                self.assertIsInstance(caught.exception, McpToolRefusal)
                self.assertEqual(caught.exception.code, code)
                self.assertEqual(caught.exception.payload, payload)
                self.assertFalse(hasattr(caught.exception, "failure_phase"))


if __name__ == "__main__":
    unittest.main()
