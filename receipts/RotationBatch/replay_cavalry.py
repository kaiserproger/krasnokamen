"""Replay the cavalry facing rule on the MotionYaw drive probe.

Current rule (entity_motion::step, legacy_facing branch): hold under
`battle_holds_facing`, else `look` at the post-physics velocity (= the resolved
displacement direction; `look` turns at 90 deg/tick).

Candidate rule (BATTLE-CAVALRY-HORSE-YAW-SWAY): on a tick whose step the world
clipped horizontally, face the wanted drive (vanilla MoveControl's wanted point)
instead of the clipped velocity, pitch still from the resolved velocity.

Record layout (motion_probe.patch): u32 tick, i32 id, u32 wire type, u8 flags,
f32 drive x, drive z, impulse x, impulse z, resolved dx, dz, velocity x, z
before the step, yaw and head before, yaw and head after.
"""
import math, struct, sys
from collections import Counter, defaultdict

REC = struct.Struct('<IiIB12f')
TICK = 0.05  # mc_physics::TICK_SECONDS
FLOOR = 0.005

def wrap(d):
    d = math.fmod(d, 360.0)
    if d > 180.0: d -= 360.0
    if d <= -180.0: d += 360.0
    return d

def yaw_of(dx, dz):
    return -math.degrees(math.atan2(dx, dz))

def turn(cur, wanted, limit):
    d = wrap(wanted - cur)
    return cur + max(-limit, min(limit, d))

def look_yaw(yaw, vx, vz):
    if math.hypot(vx, vz) <= 1e-7:
        return yaw
    return turn(yaw, yaw_of(vx, vz), 90.0)

def main(path):
    per = defaultdict(list)
    with open(path, 'rb') as fh:
        data = fh.read()
    n = len(data) // REC.size
    for i in range(n):
        tick, eid, ttype, flags, *v = REC.unpack_from(data, i * REC.size)
        per[eid].append((tick, ttype, flags, v))
    calib = Counter()
    stats = Counter()
    fixed_turns = []
    seq_horses = 0
    for eid, seq in per.items():
        seq.sort(key=lambda r: r[0])
        if not seq or seq[0][1] != 67:
            continue
        seq_horses += 1
        steps = 0
        best_run = 0
        for tick, ttype, flags, v in seq:
            battle, target = bool(flags & 2), bool(flags & 1)
            if ttype != 67 or not battle or target:
                continue
            dx, dz = v[4], v[5]
            vx, vz = v[6], v[7]
            yaw, yaw_after = v[8], v[10]
            drive_x, drive_z = v[0], v[1]
            imp_x, imp_z = v[2], v[3]
            want_x = (drive_x + imp_x) * TICK
            want_z = (drive_z + imp_z) * TICK
            clip_x = abs(want_x - dx) > 1e-12
            clip_z = abs(want_z - dz) > 1e-12
            after_x = 0.0 if clip_x else want_x / TICK
            after_z = 0.0 if clip_z else want_z / TICK
            disp2 = dx * dx + dz * dz
            hold = disp2 <= FLOOR * FLOOR or dx * vx + dz * vz < 0.0
            # calibration: current rule
            cur = yaw if hold else look_yaw(yaw, after_x, after_z)
            if abs(wrap(cur - yaw_after)) > 1e-3:
                calib['mismatch'] += 1
            else:
                calib['match'] += 1
            clipped = clip_x or clip_z
            stats['ticks'] += 1
            stats['clipped'] += clipped
            if hold:
                cand = yaw
            elif clipped and math.hypot(drive_x, drive_z) > 1e-7:
                cand = turn(yaw, yaw_of(drive_x, drive_z), 90.0)
            else:
                cand = look_yaw(yaw, after_x, after_z)
            stats['cur_turn'] += abs(wrap(cur - yaw)) > 1e-4
            stats['cur_45'] += abs(wrap(cur - yaw)) >= 45.0
            stats['cand_turn'] += abs(wrap(cand - yaw)) > 1e-4
            stats['cand_45'] += abs(wrap(cand - yaw)) >= 45.0
            if abs(wrap(cur - yaw)) >= 45.0 and abs(wrap(cand - yaw)) < 45.0:
                stats['cur45_fixed'] += 1
            if abs(wrap(cur - yaw)) < 45.0 and abs(wrap(cand - yaw)) >= 45.0:
                stats['new45'] += 1
            # alternating swings: same horse, opposite sign, consecutive framed turns
            last = fixed_turns[-1] if fixed_turns else None
            s = wrap(cur - yaw)
            if last and last[0] == eid and abs(s) >= 45.0 and abs(last[1]) >= 45.0 and s * last[1] < 0:
                stats['cur_alternations'] += 1
            if last and last[0] == eid:
                cs = wrap(cand - yaw)
                if abs(cs) >= 45.0 and abs(last[2]) >= 45.0 and cs * last[2] < 0:
                    stats['cand_alternations'] += 1
            fixed_turns.append((eid, s, wrap(cand - yaw)))
    print('records', n, 'horse rows', seq_horses)
    print('calibration', dict(calib))
    print('stats', dict(stats))
    print('cur 45 %', stats['cur_45'] / max(stats['ticks'], 1),
          'cand 45 %', stats['cand_45'] / max(stats['ticks'], 1))

if __name__ == '__main__':
    main(sys.argv[1])
