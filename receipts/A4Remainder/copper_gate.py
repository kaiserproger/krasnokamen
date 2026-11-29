#!/usr/bin/env python3
"""Run the stock A4 copper scenario with a server Play-stream custody witness.

Invoke through scene-slot.sh and mem-run.sh with private display/audio, as in
A4HorizonClient/run_cases.sh. This reuses the retained stock client and adapter.
"""
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve()
TREE = HERE.parents[2]
WORK = TREE.parents[1] if TREE.parent.name == 'wt' else TREE.parent
PRIOR = WORK / 'receipts/A4HorizonClient'
WATCHED = (2, 201, 12)
CONTROL = (16, 201, 12)
SECTIONS = {tuple(coordinate // 16 for coordinate in pos) for pos in (WATCHED, CONTROL)}
FRESH = 'minecraft:copper_chest'
AGED = {'minecraft:exposed_copper_chest', 'minecraft:weathered_copper_chest',
        'minecraft:oxidized_copper_chest'}
OLD_GOLEM_CHECK = """    for _ in range(600):
        if block(2, 12)['lid'] > 0:
            break
        d('wait', ticks=5)
    else:
        raise Failed('the golem never opened the chest')
    d('command', command='gamerule random_tick_speed 30000')
    assert oxidizes(16, 12, 200), 'the control never oxidized'
    state = block(2, 12)
    assert state['lid'] > 0, 'the golem closed the chest before the control oxidized'
    assert state['block'] == 'minecraft:copper_chest', state
    for _ in range(160):
        state = block(2, 12)
        if state['lid'] >= 1:
            assert state['block'] == 'minecraft:copper_chest', state
        elif state['block'] != 'minecraft:copper_chest':
            break
        d('wait', ticks=5)
    else:
        raise Failed('the chest did not weather once the golem closed it')
"""


def is_opener(event, pos, value):
    return (event['pos'] == pos and event['kind'] == 'block_event'
            and event['action'] == 1 and event['parameter'] == value)


def prove_custody(events, opened, closed):
    assert opened['block'] == FRESH, ('golem opened an already aged chest', opened)
    trial = [e for e in events if e['packet'] > opened['packet']]
    assert not any(is_opener(e, CONTROL, 1) for e in events), 'control chest had an opener'
    control = next((e for e in trial if e['pos'] == CONTROL
                    and e.get('state') == 'minecraft:oxidized_copper_chest'), None)
    assert control and control['packet'] < closed['packet'], 'control did not fully oxidize during custody'
    age = next((e for e in trial if e['pos'] == WATCHED and 'state' in e
                and e['state'] != FRESH), None)
    assert age and age['state'] in AGED, ('no genuine age transition after release', age)
    if age['packet'] < closed['packet']:
        # plan_block_event publishes the current block state immediately before the
        # opener bit. Accept only that exact prelude, not earlier weathering packets.
        assert (age['kind'] == 'block_update' and age['packet'] + 1 == closed['packet']
                and age['state'] == closed['block']), ('chest aged with custody held', age, closed)
    assert not any(is_opener(e, WATCHED, 1) for e in trial
                   if closed['packet'] < e['packet'] < age['packet']), 'chest reopened before aging'
    return {'open': opened, 'control_oxidized': control, 'close': closed, 'first_age': age}


def main():
    archive = WORK / 'wt/A4HorizonClient/.analysis/horizon-stock-source'
    sys.path[:0] = [str(TREE), str(archive / 'tools'), str(PRIOR),
                    str(WORK / 'receipts/HzClientQA')]
    import agent_control_e2e  # Adapter binds the archived upstream module.
    import run_stock_suite as stock
    import server_scenarios as adapter
    from tools.harness.backends.light_wire import LightWireProxy, Reader

    assert adapter.upstream is agent_control_e2e
    stock.WT, stock.OUT = TREE, WORK / 'receipts/A4Remainder'
    reports = TREE / 'data/vanilla/26.3/reports'
    blocks = json.loads((reports / 'blocks.json').read_text())
    states = {state['id']: name for name, block in blocks.items()
              for state in block['states'] if name == FRESH or name in AGED}
    registry = json.loads((reports / 'registries.json').read_text())['minecraft:block']['entries']
    types = {item['protocol_id']: name for name, item in registry.items()
             if name == FRESH or name in AGED}
    play = json.loads((reports / 'packets.json').read_text())['play']['clientbound']
    ids = {play[f'minecraft:{name}']['protocol_id']: name for name in
           ('block_update', 'block_event', 'section_blocks_update')}
    original_make, original_run = adapter.make_scenario, adapter.run
    events, packet, proxy, proof = [], 0, None, None

    def signed(value, bits):
        sign = 1 << (bits - 1)
        return ((value & (2 * sign - 1)) ^ sign) - sign

    def observe(_wire, phase, packet_id, payload):
        nonlocal packet
        if phase != 'play':
            return
        packet += 1
        kind = ids.get(packet_id)
        if kind is None:
            return
        r = Reader(payload)
        packed = int.from_bytes(r.take(8), 'big')
        if kind == 'section_blocks_update':
            x, y, z = signed(packed >> 42, 22), signed(packed, 20), signed(packed >> 20, 22)
            if (x, y, z) not in SECTIONS:
                return
            for _ in range(r.varint()):
                value = 0
                for shift in range(0, 70, 7):
                    byte = r.take(1)[0]
                    value |= (byte & 127) << shift
                    if byte < 128:
                        break
                else:
                    raise ValueError('oversized section block VarLong')
                pos = (x * 16 + ((value >> 8) & 15), y * 16 + (value & 15), z * 16 + ((value >> 4) & 15))
                if pos in (WATCHED, CONTROL):
                    state = value >> 12
                    events.append(dict(packet=packet, kind=kind, pos=pos, state=states.get(state, state)))
            return
        pos = (signed(packed >> 38, 26), signed(packed, 12), signed(packed >> 12, 26))
        if pos not in (WATCHED, CONTROL):
            return
        event = dict(packet=packet, kind=kind, pos=pos)
        if kind == 'block_event':
            action, parameter = r.take(2)
            block = r.varint()
            event.update(action=action, parameter=parameter, block=types.get(block, block))
        else:
            state = r.varint()
            event['state'] = states.get(state, state)
        events.append(event)

    def check_golem(d, block, oxidizes):
        nonlocal proof
        for _ in range(600):
            opened = proxy.query(lambda _: next((e for e in events if is_opener(e, WATCHED, 1)), None))
            if opened:
                break
            d('wait', ticks=5)
        else:
            raise adapter.upstream.Failed('the golem never opened the chest on the wire')
        d('command', command='gamerule random_tick_speed 30000')
        assert oxidizes(16, 12, 200), 'the control never oxidized in the client'
        for _ in range(160):
            state = block(2, 12)
            trace = proxy.query(lambda _: events.copy())
            closed = next((e for e in trace if e['packet'] > opened['packet']
                           and is_opener(e, WATCHED, 0)), None)
            if closed and state['block'] in AGED:
                proof = prove_custody(trace, opened, closed)
                proof['client_age_sample'] = state  # lid is retained only as a diagnostic
                print('GOLEM_CUSTODY', json.dumps(proof), flush=True)
                return
            d('wait', ticks=5)
        raise adapter.upstream.Failed('no native close and client-visible weathering within the original budget')

    def make(which, address, negative=False):
        nonlocal proxy
        assert which == 'copper-chest' and not negative
        proxy = LightWireProxy(int(address.rsplit(':', 1)[1]), run_root,
                               packet_observer=observe, decode_light=False)
        _, text = original_make(which, proxy.address)
        assert text.count(OLD_GOLEM_CHECK) == 1, 'upstream copper check changed'
        text = text.replace(OLD_GOLEM_CHECK, '    check_golem(d, block, oxidizes)\n', 1)
        namespace = dict(vars(adapter.upstream), ADDRESS=proxy.address, check_golem=check_golem)
        exec(compile(text, str(run_root / 'adapted_scenario.py'), 'exec'), namespace)
        return namespace['copper_chest_scenario'], text

    def run(which, iteration, *args, **kwargs):
        nonlocal run_root
        run_root = adapter.OUT / f'{which}-{iteration}'
        try:
            result = original_run(which, iteration, *args, **kwargs)
        finally:
            if proxy is not None:
                proxy.close()
                connections = sum(wire.played for wire in proxy.connections)
                (run_root / 'copper-wire.json').write_text(json.dumps({
                    'decoder_errors': proxy.errors, 'play_connections': connections,
                    'proof': proof, 'trace': events,
                }, indent=2) + '\n')
        if result['result'] == 'pass' and (proxy.errors or connections != 1 or proof is None):
            return {'result': 'fail', 'error': 'incomplete native custody wire witness'}
        return result

    run_root = None
    adapter.make_scenario, adapter.run = make, run
    return stock.main()


if __name__ == '__main__':
    sys.exit(main())
