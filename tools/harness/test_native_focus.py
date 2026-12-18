"""Live Weston controls for native_focus.acquire disappearing-window races.

native_focus lists a parent with XQueryTree, then probes each child
(_NET_WM_PID property, attributes, subtree). A child destroyed after the
listing but before its probe answers BadWindow; discovery must skip only
that child and still focus the surviving mapped window owned by the expected
PID, while losing the selected window during the raise must still fail.

Deterministic staging without timers: each test wraps the one real libX11
probe that applies to its victim. The wrapper destroys the victim through
the owner connection and syncs it immediately before forwarding that very
probe, so the X server itself answers the production scan with a genuine
BadWindow for a window that no longer exists.
"""
import ctypes as c
import ctypes.util
import os
import tempfile
from pathlib import Path
import unittest
from unittest.mock import patch

from . import runtime
from .backends import native_focus

WINDOW, PTR = c.c_ulong, c.c_void_p
_REAL_CDLL = c.CDLL


def _swallow_errors(_display, _event):
    return 0


# Kept alive for the process: XSetErrorHandler borrows this callback.
_ERROR_HANDLER = c.CFUNCTYPE(c.c_int, PTR, PTR)(_swallow_errors)

_X11 = None


def _libx11():
    global _X11
    if _X11 is None:
        path = ctypes.util.find_library("X11")
        if not path:
            raise unittest.SkipTest("libX11 unavailable")
        _X11 = _REAL_CDLL(path)
        signatures = {
            "XOpenDisplay": (PTR, [c.c_char_p]),
            "XDefaultRootWindow": (WINDOW, [PTR]),
            "XInternAtom": (WINDOW, [PTR, c.c_char_p, c.c_int]),
            "XCreateSimpleWindow": (WINDOW, [PTR, WINDOW, c.c_int, c.c_int,
                                              c.c_uint, c.c_uint, c.c_uint,
                                              WINDOW, WINDOW]),
            "XMapWindow": (c.c_int, [PTR, WINDOW]),
            "XDestroyWindow": (c.c_int, [PTR, WINDOW]),
            "XChangeProperty": (c.c_int, [PTR, WINDOW, WINDOW, WINDOW,
                                          c.c_int, c.c_int, PTR, c.c_int]),
            "XQueryTree": (c.c_int, [PTR, WINDOW, c.POINTER(WINDOW),
                                     c.POINTER(WINDOW),
                                     c.POINTER(c.POINTER(WINDOW)),
                                     c.POINTER(c.c_uint)]),
            "XGetInputFocus": (c.c_int, [PTR, c.POINTER(WINDOW),
                                         c.POINTER(c.c_int)]),
            "XSync": (c.c_int, [PTR, c.c_int]),
            "XCloseDisplay": (c.c_int, [PTR]),
            "XFree": (c.c_int, [PTR]),
            "XSetErrorHandler": (PTR, [PTR]),
        }
        for name, (restype, argtypes) in signatures.items():
            fn = getattr(_X11, name)
            fn.restype, fn.argtypes = restype, argtypes
        _X11.XSetErrorHandler(c.cast(_ERROR_HANDLER, PTR))
    return _X11


class _Connection:
    def __init__(self, display):
        self.x = _libx11()
        self.display = self.x.XOpenDisplay(display.encode())
        if not self.display:
            raise RuntimeError(f"cannot open {display}")
        self.root = self.x.XDefaultRootWindow(self.display)
        self.pid_atom = self.x.XInternAtom(self.display, b"_NET_WM_PID", 0)

    def close(self):
        if self.display:
            self.x.XCloseDisplay(self.display)
            self.display = None

    def sync(self):
        self.x.XSync(self.display, 0)

    def create(self, parent=None):
        return self.x.XCreateSimpleWindow(
            self.display, parent if parent is not None else self.root,
            0, 0, 16, 16, 0, 0, 0)

    def map(self, window):
        self.x.XMapWindow(self.display, window)

    def destroy(self, window):
        self.x.XDestroyWindow(self.display, window)

    def set_pid(self, window, pid):
        value = WINDOW(pid)
        self.x.XChangeProperty(self.display, window, self.pid_atom, 6, 32, 0,
                               c.cast(c.byref(value), PTR), 1)

    def children(self, parent=None):
        root_r, parent_r, count = WINDOW(), WINDOW(), c.c_uint()
        kids = c.POINTER(WINDOW)()
        ok = self.x.XQueryTree(self.display,
                               parent if parent is not None else self.root,
                               c.byref(root_r), c.byref(parent_r),
                               c.byref(kids), c.byref(count))
        if not ok:
            raise RuntimeError("XQueryTree failed")
        try:
            return [kids[i] for i in range(count.value)]
        finally:
            if kids:
                self.x.XFree(kids)

    def input_focus(self):
        focused, revert = WINDOW(), c.c_int()
        self.x.XGetInputFocus(self.display, c.byref(focused), c.byref(revert))
        return focused.value


class _Intercepted:
    """ctypes function stand-in forwarding to the real libX11 function."""

    def __init__(self, fn, hook):
        object.__setattr__(self, "_fn", fn)
        object.__setattr__(self, "_hook", hook)

    def __setattr__(self, name, value):
        if name in ("restype", "argtypes"):
            setattr(object.__getattribute__(self, "_fn"), name, value)
        else:
            object.__setattr__(self, name, value)

    def __getattr__(self, name):
        return getattr(object.__getattribute__(self, "_fn"), name)

    def __call__(self, *args):
        object.__getattribute__(self, "_hook")(args)
        return object.__getattribute__(self, "_fn")(*args)


class _X11Proxy:
    """CDLL stand-in whose named probes run a hook before forwarding."""

    def __init__(self, real):
        self._real = real
        self._hooks = {}  # (function name, window id) -> callable()

    def arm(self, function_name, window_id, action):
        self._hooks[(function_name, int(window_id))] = action

    def __getattr__(self, name):
        fn = getattr(self._real, name)
        armed = [key for key in self._hooks if key[0] == name]
        if not armed:
            return fn

        def hook(args, _armed=armed, _name=name):
            for key in list(_armed):
                if int(args[1]) == key[1]:
                    self._hooks.pop(key)()
                    _armed.remove(key)

        return _Intercepted(fn, hook)


class NativeFocusDiscoveryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = tempfile.TemporaryDirectory()
        cls.addClassCleanup(root.cleanup)
        process, cls.display, _ = runtime.start_weston(Path(root.name), (640, 480))
        cls.addClassCleanup(runtime.stop_process, process)

    def setUp(self):
        self.conn = _Connection(self.display)
        self.addCleanup(self.conn.close)
        self.fired = []

    def _acquire(self, hooks):
        """Run production acquire with libX11 probes wrapped by `hooks`.

        hooks maps (libX11 function name, victim window id) to an action run
        once, immediately before that real probe is forwarded to the server.
        """
        proxies = []

        def factory(path):
            proxy = _X11Proxy(_REAL_CDLL(path))
            for (function_name, window_id), action in hooks.items():
                proxy.arm(function_name, window_id, action)
            proxies.append(proxy)
            return proxy

        with patch("ctypes.CDLL", factory):
            return native_focus.acquire(self.display, os.getpid(), 10)

    def _destroy_before(self, function_name, victim):
        def action():
            self.fired.append(function_name)
            self.conn.destroy(victim)
            self.conn.sync()

        return {(function_name, int(victim)): action}

    def _mapped_owner_window(self):
        window = self.conn.create()
        self.conn.set_pid(window, os.getpid())
        self.conn.map(window)
        return window

    def _assert_survivor_focused(self, survivor, function_name):
        result = self._acquire(self._destroy_before(function_name, self._victim))
        self.assertEqual(self.fired, [function_name])
        self.assertEqual(result["window_id"], survivor)
        self.assertTrue(result["x_server_focus_verified"])
        self.assertEqual(self.conn.input_focus(), survivor)

    def test_two_independent_clients_share_the_private_display(self):
        other = _Connection(self.display)
        self.addCleanup(other.close)
        mine = self.conn.create()
        theirs = other.create()
        self.conn.sync()
        other.sync()
        self.assertIn(mine, other.children())
        self.assertIn(theirs, self.conn.children())
        other.close()
        self.assertIn(mine, self.conn.children())
        self.assertIn(self.conn.create(), self.conn.children())

    def test_disappearing_child_does_not_abort_focus_of_surviving_mapped_window(self):
        self._victim = self.conn.create()
        survivor = self._mapped_owner_window()
        self.conn.sync()
        order = self.conn.children()
        self.assertLess(order.index(self._victim), order.index(survivor))
        self._assert_survivor_focused(survivor, "XGetWindowProperty")

    def test_disappearing_container_does_not_abort_focus_of_surviving_mapped_window(self):
        self._victim = self.conn.create()
        self.conn.create(parent=self._victim)
        survivor = self._mapped_owner_window()
        self.conn.sync()
        order = self.conn.children()
        self.assertLess(order.index(self._victim), order.index(survivor))
        self._assert_survivor_focused(survivor, "XQueryTree")

    def test_window_lost_during_attribute_lookup_does_not_abort_focus_of_survivor(self):
        self._victim = self._mapped_owner_window()
        survivor = self._mapped_owner_window()
        self.conn.sync()
        order = self.conn.children()
        self.assertLess(order.index(self._victim), order.index(survivor))
        self._assert_survivor_focused(survivor, "XGetWindowAttributes")

    def test_window_lost_during_raise_still_fails(self):
        target = self._mapped_owner_window()
        self.conn.sync()
        with self.assertRaises(RuntimeError) as caught:
            self._acquire(self._destroy_before("XRaiseWindow", target))
        self.assertEqual(self.fired, ["XRaiseWindow"])
        self.assertIn("X11 focus protocol error: (3,", str(caught.exception))
        self.assertNotEqual(self.conn.input_focus(), target)


if __name__ == "__main__":
    unittest.main()
