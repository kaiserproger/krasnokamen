#!/usr/bin/env python3
"""Replay the old proxy on its real red sample and the new gate on wire traces."""
import ast
import json

from copper_gate import AGED, PRIOR, WATCHED, is_opener, prove_custody


def main():
    prior = PRIOR / 'runs'
    source = (prior / 'copper-chest-1/adapted_scenario.py').read_text()
    original = ast.parse(source).body[0]
    old_loop = next(node for node in original.body if isinstance(node, ast.For)
                    and isinstance(node.iter, ast.Call) and node.iter.args[0].value == 160)
    original_check = compile(ast.Module(body=[old_loop], type_ignores=[]),
                             '<retained original copper loop>', 'exec')
    with (prior / 'copper-chest-1.log').open() as log:
        samples = (json.loads(line)['reply'] for line in log
                   if line.startswith('{"mode": "mcp", "request": ["block",'))
        red = next(sample for sample in samples
                   if tuple(sample['pos']) == WATCHED and sample['block'] in AGED)
    try:
        exec(original_check, {'block': lambda *_: red})
    except AssertionError as error:
        assert error.args == (red,)
        print('OLD_PROXY_EXPECTED_RED', json.dumps(red))
    else:
        raise AssertionError('original predicate did not reject its real red sample')

    for run in (91, 92, 93):
        wire = json.loads((prior / f'copper-chest-{run}/copper-wire.json').read_text())
        assert not wire['decoder_errors'] and wire['play_connections'] == 1
        # The older capture stored only relevant packets. Fresh live verdicts
        # additionally require consecutive indices in the full Play stream.
        events = [dict(event, packet=i, pos=tuple(event['pos']))
                  for i, event in enumerate(e for e in wire['trace'] if e['kind'] != 'mcp_block')]
        opened = next(e for e in events if is_opener(e, WATCHED, 1))
        closed = next(e for e in events if is_opener(e, WATCHED, 0))
        age = prove_custody(events, opened, closed)['first_age']
        print(f'RETAINED_TRACE_GREEN run={run} age={age["state"]}')

        # Counterexample: same observed aging packet, but injected earlier in
        # the held interval. Keep the true close packet and control unchanged.
        early = events.copy()
        early.insert(opened['packet'] + 1, dict(age, packet=opened['packet'] + 0.5))
        try:
            prove_custody(early, opened, closed)
        except AssertionError as error:
            assert error.args[0][0] == 'chest aged with custody held', error
            print(f'EARLY_WEATHERING_COUNTEREXAMPLE_REJECTED run={run}')
        else:
            raise AssertionError('custody check accepted early weathering')


if __name__ == '__main__':
    main()
