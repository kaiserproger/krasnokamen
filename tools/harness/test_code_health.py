"""Exercise the real harness, Cargo child, advisory output and failure receipts."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from .runtime import REPO_ROOT


def growing(symbol='publish', sites=1):
    pair = '        writes.retain(|&old| old != pos);\n        writes.push(pos);\n'
    return (f'fn {symbol}(writes: &mut Vec<i32>, changes: Vec<i32>) {{\n'
            '    for pos in changes {\n' + pair * sites + '    }\n}\n')


class CodeHealthProcessTests(unittest.TestCase):
    def test_real_advisory_never_swallows_a_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            # Only the core input changes. Cargo and the CLI see an actual workspace;
            # runtime.py resolves its own location to determine the command cwd.
            core = root / 'crates/mc-core'
            (core / 'src').mkdir(parents=True)
            (core / 'src/utils.rs').write_text('pub fn helper() {}\n')
            for path in (REPO_ROOT / 'crates').iterdir():
                if path.name != 'mc-core' and path.is_dir():
                    (root / 'crates' / path.name).symlink_to(path, target_is_directory=True)
            for name in ('Cargo.toml', 'Cargo.lock', 'crates/mc-core/Cargo.toml'):
                shutil.copyfile(REPO_ROOT / name, root / name)
            tools = root / 'tools/harness'
            tools.mkdir(parents=True)
            for path in (REPO_ROOT / 'tools/harness').iterdir():
                if path.name == 'runtime.py':
                    shutil.copyfile(path, tools / path.name)
                elif path.name != '__pycache__':
                    (tools / path.name).symlink_to(path, target_is_directory=path.is_dir())

            def run(name, source, expected):
                (core / 'src/lib.rs').write_text(source)
                receipts = root / name
                # This workspace has its own source identity. Cargo can otherwise
                # reuse a foreign xtask with newer timestamps at the same paths.
                env = dict(os.environ, PYTHONPATH='', CARGO_TARGET_DIR=str(root / 'target'),
                           KRASNOKAMEN_VALIDATION_ROOT=str(receipts))
                proc = subprocess.run(
                    [sys.executable, '-m', 'tools.harness', 'run', 'code-health'],
                    cwd=root, env=env, text=True, capture_output=True, timeout=180,
                )
                receipt, = receipts.rglob('result.json')
                result = json.loads(receipt.read_text())
                log = (receipt.parent / 'code-health.log').read_text()
                self.assertEqual(proc.returncode, expected, proc.stdout + proc.stderr + log)
                self.assertEqual(result['exits'], [expected], log)
                if growing() in source:
                    self.assertIn('WARN PERF001: crates/mc-core/src/lib.rs:3', proc.stdout)
                report = (receipt.parent / 'code-health.json').read_bytes()
                return proc.stdout, log[log.index('Krasnokamen code-health report'):], report

            stdout, text, report = run('warning', growing(), 0)
            self.assertIn('publish', stdout)
            warning, = [item for item in json.loads(report)['findings']
                        if item['path'] == 'crates/mc-core/src/lib.rs']
            self.assertIn(warning['text'], stdout)
            self.assertEqual(warning['growth_line'], 4)
            self.assertEqual(warning['confidence'], 'syntax')
            self.assertIn(warning['condition'], stdout)
            self.assertIn(warning['suggestion'], stdout)
            self.assertIn(warning['test'], stdout)
            self.assertEqual((text, report), run('repeat', growing(), 0)[1:])
            # Multiple branches of a single loop must not exhaust the display
            # budget or collapse distinct sites in the machine-readable report.
            grouped = growing(sites=6) + growing('second')
            output, _, full = run('grouped', grouped, 0)
            self.assertIn('second (syntax)', output)
            self.assertEqual(output.count('publish (syntax)'), 1)
            self.assertEqual(sum(f['path'] == warning['path'] for f in json.loads(full)['findings']), 7)
            (core / 'src/tick.rs').write_text(
                'pub struct TickState { pub entities: crate::entities::EntityStore }')
            query = """use crate::tick::TickState;
fn closest(s: &TickState, id: Slot) -> Option<Slot> {
    s.entities.slots().filter_map(|i| eligible(id, i)).min_by(distance)
}
fn choose(s: &TickState, ids: Vec<Slot>) {
    for id in ids { let selected = closest(s, id); }
}
"""
            (core / 'src/queries.rs').write_text(query)
            both = growing() + 'mod entities { pub struct EntityStore; } mod tick; mod queries;'
            out, text, full = run('both', both, 0)
            search, = [item for item in json.loads(full)['findings'] if item.get('rule') == 'PERF002']
            self.assertEqual((search['symbol'], search['helper'], search['source'], search['consumer']),
                             ('queries::choose', 'queries::closest', 'EntityStore::slots', 'min_by'))
            self.assertEqual((search['line'], search['consumer_line'], search['call_line']), (3, 3, 6))
            self.assertEqual(search['confidence'], 'syntax')
            self.assertIn(search['text'], out)
            self.assertIn('G*E', search['visits'])
            self.assertIn('item_slots', search['suggestion'])
            self.assertEqual((text, full), run('both-repeat', both, 0)[1:])
            (core / 'src/queries.rs').write_text(query.replace('.slots()', '.item_slots()'))
            _, _, indexed = run('indexed', both, 0)
            self.assertFalse(any(item.get('rule') == 'PERF002' for item in json.loads(indexed)['findings']))
            page = """fn page(rows: &[u8], limit: usize) {
    let mut matches = rows.iter().filter(|&&v| v != 0);
    let page: Vec<_> = matches.by_ref().take(limit).collect();
    let more = matches.next().is_some();
}
"""
            out, _, full = run('filter-page', page, 0)
            scan, = [item for item in json.loads(full)['findings'] if item.get('rule') == 'PERF014']
            self.assertEqual((scan['severity'], scan['confidence'], scan['receiver']),
                             ('warn', 'syntax', 'matches'))
            self.assertEqual((scan['line'], scan['take_line'], scan['lookahead_line']), (2, 3, 4))
            self.assertIn(scan['text'], out)
            self.assertIn('lookahead', scan['visits'])
            _, _, bounded = run('bounded-input', page.replace('.iter()', '.iter().take(8)'), 0)
            self.assertFalse(any(item.get('rule') == 'PERF014' for item in json.loads(bounded)['findings']))
            chain = """mod facade {
    pub fn start(n:u32)->u32 { send(n) }
    fn send(n:u32)->u32 { save(n) }
    fn save(n:u32)->u32 { if n>1 { if n>3 { return 3; } } n }
}
"""
            pairs = """mod storage {
    pub struct Counters { reads:u32, errors:u32 }
    impl Counters {
        fn first(&self)->u32 { self.reads }
        fn second(&self)->u32 { self.first() }
        fn third(&self)->u32 { self.errors }
        fn fourth(&self)->u32 { self.errors + 1 }
    }
}
"""
            out, _, raw = run('architecture', chain + pairs, 0)
            graph = json.loads(raw)
            core_sites = [s for s in graph['findings'] if s['path'] == warning['path']]
            adapters, clusters = core_sites
            self.assertEqual(adapters['chain'], ['start', 'send', 'save'])
            self.assertEqual(clusters['fields']['third'], ['errors'])
            self.assertEqual({frozenset(g) for g in clusters['groups']},
                             {frozenset(['first', 'second']), frozenset(['third', 'fourth'])})
            self.assertIn('ARCH017', out)
            self.assertIn('ARCH023', out)
            facade = graph['architecture']['modules']['facade']
            self.assertEqual((facade['pub_functions'], facade['forwarders']), (1, 2))
            self.assertEqual(facade['peak']['nesting_cost'], 3)
            self.assertEqual(facade['peak']['symbol'], 'facade::save')
            _, _, legitimate = run('adapters',
                chain.replace('save(n)', 'save(n + 1)') +
                pairs.replace('self.first()', 'self.first() + self.third()') +
                '#[cfg(test)] mod hidden {' + chain + pairs + '}', 0)
            self.assertFalse(any(s['path'] == warning['path'] for s in json.loads(legitimate)['findings']))

            def git(*args, text=''):
                return subprocess.run(['git', *args], cwd=root, input=text, capture_output=True,
                                      text=True, check=True).stdout.strip()

            # A real immutable tree, without an index, checkout or committed fixture.
            git('init', '--quiet')

            def tree(entries):
                return git('mktree', text=''.join(f'040000 tree {oid}\t{name}\n'
                                                 for name, oid in entries.items()))

            def crate(source):
                blob = git('hash-object', '-w', '--stdin', text=source)
                src = git('mktree', text=f'100644 blob {blob}\tlib.rs\n')
                return tree({'src': src})

            empty = crate('')
            members = dict.fromkeys(graph['architecture']['crates'], empty)
            edges = 'mod a {fn f(){ crate::b::f(); }} mod b {pub fn f(){}} mod c {pub fn f(){}}'
            members['mc-core'] = crate(edges + '\n' + growing())
            base = tree({'crates': tree(members)})

            def cli(source, *args, status=0):
                (core / 'src/lib.rs').write_text(source)
                env = dict(os.environ, CARGO_TARGET_DIR=str(root / 'target'))
                proc = subprocess.run(['cargo', 'run', '-p', 'xtask', '--', 'code-health',
                                       '--format', 'json', *args], cwd=root, env=env,
                                      text=True, capture_output=True, timeout=180)
                self.assertEqual(proc.returncode, status, proc.stderr + proc.stdout[:800])
                return json.loads(proc.stdout)

            changed = '\n\n' + edges.replace('crate::b', 'crate::c') + '\n' + growing(sites=2)
            report = cli(changed, '--diff', base, '--explain', 'PERF001')
            diff = report['diff']
            self.assertEqual(diff['base_tree'], base)
            self.assertEqual(diff['modules']['a']['added_dependencies'], ['c'])
            self.assertEqual(diff['modules']['a']['removed_dependencies'], ['b'])
            self.assertEqual(diff['ccd'], [4, 4])
            self.assertEqual(report['explanation']['rule'], 'PERF001')
            self.assertEqual([report['findings'][i]['growth_line'] for i in diff['new_warning_indices']
                              if report['findings'][i]['path'] == warning['path']], [9])
            self.assertFalse(diff['removed_warnings'])
            amended = cli(changed.replace('in changes', 'in changes.into_iter()'),
                          '--diff', base)['diff']
            self.assertEqual(len(amended['removed_warnings']), 1)
            self.assertIn('in changes', amended['removed_warnings'][0]['expression'])
            blocked = cli(changed + 'mod utils;', '--diff', base, status=1)
            self.assertTrue(any(s['severity'] == 'fail' and 'generic utils' in s['text']
                                for s in blocked['findings']))
            members['mc-core'] = crate('mod missing;')
            missing = cli(changed, '--diff', tree({'crates': tree(members)}), status=1)
            self.assertFalse(missing['complete'])
            self.assertNotIn('diff', missing)
            self.assertTrue(any('missing' in s['text'] for s in missing['findings']))
            _, _, clean = run('clean', 'pub fn publish() {}', 0)
            self.assertTrue(json.loads(clean)['complete'])
            self.assertFalse(any(item['path'] == warning['path'] for item in json.loads(clean)['findings']))
            for name, source in [('old', ''), ('mixed', growing())]:
                out, log, data = run(name, source + 'mod utils;\n', 1)
                self.assertIn('generic utils/common/shared module', log)
                self.assertTrue(json.loads(data)['complete'])
                if source:
                    self.assertIn(warning['text'], out)
            _, log, broken = run('broken', 'pub fn (', 1)
            self.assertIn('parse failed', log)
            self.assertFalse(json.loads(broken)['complete'])
