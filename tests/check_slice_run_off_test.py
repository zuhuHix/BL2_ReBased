"""Synthetic tests for tools/check_slice_run_off.py (no game or binary needed; every row is invented here).

AI-assisted (Claude Code), lane SLICE-RUN-OFF. The rows follow the format crates/ow-cli/src/cmd/slice_gate.rs prints; the
link names come from the checker's own list, and the stops are made-up texts.
"""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'tools'))
import check_slice_run_off as chk  # noqa: E402

NO_DRIVER = {'pick_up_gun', 'pick_up_aimed_not_nearest'}
OWN_DRIVER = {'equip_gun': 'equip-run', 'phaselock_enemy': 'phaselock-cast', 'reach_fight_area': 'sanctuary-walk'}


def stop(text='synthetic stop', native='', record=''):
    return {'step': 'step:1', 'native': native, 'record': record, 'text': text}


def row(n, result='ok', grading='strict', **fields):
    name = chk.NAMES[n - 1]
    out = {'n': n, 'link': name, 'grading': grading, 'result': result,
           'driver': 'none' if name in NO_DRIVER else OWN_DRIVER.get(name, 'combat-run'), 'steps': [] if name in NO_DRIVER else ['step:1'],
           'stop': None if result == 'ok' else stop(), 'blocked_by': None, 'after_errors_in': None, 'error_lines': [],
           'scope': 'synthetic scope'}
    out.update(fields)
    return out


def all_ok(grading='strict'):
    rows = [row(n, grading=grading) for n in range(1, 15)]
    for r in rows:
        if r['driver'] == 'none':
            # A link without a driver is never ok: a passing run has an evidence-checked driver for every link (a
            # synthetic one here).
            r['driver'] = 'combat-run'
        if r['driver'] == 'phaselock-cast':
            # Link 9's cast is ok after its two steps (review r1 of #568).
            r['steps'] = ['spawn', 'cast']
        if r['driver'] == 'sanctuary-walk':
            # Link 2's walk is ok only after its fight-area check (decision 2026-11-19-76).
            r['steps'] = ['load', 'spawn', 'walk', 'fight_area']
    return rows


def lines(rows):
    return [json.dumps(r) for r in rows]


class Parse(unittest.TestCase):
    def test_fourteen_strict_ok_rows_pass(self):
        rows = chk.parse(lines(all_ok()))
        self.assertEqual(chk.counts(rows), {'ok': 14, 'notyet': 0, 'error': 0})
        self.assertTrue(chk.passes(rows))

    def test_past_errors_grading_never_passes(self):
        rows = chk.parse(lines(all_ok('past-errors')))
        self.assertFalse(chk.passes(rows))

    def test_a_notyet_or_error_row_fails_the_gate_and_is_counted(self):
        rows = all_ok()
        rows[0] = row(1, 'error', stop=stop('unbound native A.B()', 'A.B()'))
        rows[1] = row(2, 'notyet', stop=stop('no headless driver: synthetic'))
        rows[2] = row(3, 'error', blocked_by='spawn_maya')
        parsed = chk.parse(lines(rows))
        self.assertEqual(chk.counts(parsed), {'ok': 11, 'notyet': 1, 'error': 2})
        self.assertFalse(chk.passes(parsed))

    def test_order_names_and_count_are_checked(self):
        rows = all_ok()
        for broken in (rows[:13], rows[1:] + rows[:1], [dict(rows[0], link='kill_enemy')] + rows[1:]):
            with self.assertRaises(chk.Malformed):
                chk.parse(lines(broken))
        with self.assertRaises(chk.Malformed):
            chk.parse(['not json'] + lines(rows[1:]))

    def test_each_row_needs_every_field_with_its_type(self):
        for key, bad in (('result', 'pass'), ('grading', 'loose'), ('driver', 'host'), ('steps', 'x'),
                         ('scope', None), ('error_lines', [{'step': 'x'}])):
            rows = all_ok()
            rows[4] = dict(rows[4], **{key: bad})
            with self.assertRaises(chk.Malformed, msg=key):
                chk.parse(lines(rows))
        rows = all_ok()
        del rows[4]['blocked_by']
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))

    def test_a_stop_is_there_exactly_when_the_result_is_not_ok(self):
        rows = all_ok()
        rows[3] = dict(rows[3], stop=stop())
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))
        rows = all_ok()
        rows[3] = dict(rows[3], result='notyet', stop=None)
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))
        rows[3] = dict(rows[3], stop={'step': 'x', 'native': 'y', 'text': 'z'})
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))

    def test_one_grading_for_all_rows(self):
        rows = all_ok()
        rows[7] = dict(rows[7], grading='past-errors')
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))

    def test_blocked_by_names_an_earlier_link_that_is_not_ok_with_its_result(self):
        rows = all_ok()
        rows[0] = row(1, 'notyet')
        rows[2] = row(3, 'notyet', blocked_by='spawn_maya')
        chk.parse(lines(rows))
        for bad in ('kill_enemy', 'bleed_out_respawn', 'enemy_attacks_maya'):
            broken = list(rows)
            broken[2] = row(3, 'notyet', blocked_by=bad)
            with self.assertRaises(chk.Malformed, msg=bad):
                chk.parse(lines(broken))
        broken = list(rows)
        broken[2] = row(3, 'error', blocked_by='spawn_maya')
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(broken))

    def test_error_lines_only_on_a_past_errors_row_that_is_not_ok(self):
        line = [{'step': 'use', 'text': 'synthetic error line'}]
        rows = all_ok('past-errors')
        rows[9] = row(10, 'error', grading='past-errors', error_lines=line)
        chk.parse(lines(rows))
        rows[9] = row(10, 'ok', grading='past-errors', error_lines=line)
        with self.assertRaises(chk.Malformed, msg='an ok row with error lines'):
            chk.parse(lines(rows))
        rows = all_ok()
        rows[9] = row(10, 'error', error_lines=line)
        with self.assertRaises(chk.Malformed, msg='a strict row with error lines'):
            chk.parse(lines(rows))

    def test_the_equip_and_cast_drivers_are_known_and_an_unknown_one_is_malformed(self):
        rows = all_ok()
        self.assertEqual(rows[7]['driver'], 'equip-run')
        rows[8] = row(9, result='error', driver='phaselock-cast', steps=['cast'])
        chk.parse(lines(rows))
        rows[7] = dict(rows[7], driver='equip')
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))

    def test_each_one_link_driver_drives_its_own_link_only(self):
        rows = all_ok()
        rows[0] = dict(rows[0], driver='equip-run')
        with self.assertRaises(chk.Malformed, msg='equip-run on link 1'):
            chk.parse(lines(rows))
        rows = all_ok()
        rows[7] = dict(rows[7], driver='phaselock-cast', result='error', stop=stop())
        with self.assertRaises(chk.Malformed, msg='phaselock-cast on link 8'):
            chk.parse(lines(rows))

    def test_the_walk_driver_drives_link_2_only(self):
        rows = all_ok()
        rows[1] = row(2, result='notyet', steps=['load', 'spawn', 'walk', 'fight_area'],
                      stop=stop(native='the fight area of link 2', record='SLICE_RUN_PLAN.md section 3.2'))
        chk.parse(lines(rows))
        rows = all_ok()
        rows[0] = dict(rows[0], driver='sanctuary-walk')
        with self.assertRaises(chk.Malformed, msg='sanctuary-walk on link 1'):
            chk.parse(lines(rows))

    def test_a_sanctuary_walk_row_is_ok_only_after_its_fight_area_check(self):
        # Decision 2026-11-19-76: the walk driver checks arrival at the fight area (a port fixture), so its row may
        # be ok, with that check as its last step; ending at the walk, or with no steps, it may not.
        rows = all_ok()
        self.assertEqual((rows[1]['driver'], rows[1]['result']), ('sanctuary-walk', 'ok'))
        self.assertEqual(chk.counts(chk.parse(lines(rows))), {'ok': 14, 'notyet': 0, 'error': 0})
        good = rows[1]
        for steps in (['load', 'spawn', 'walk'], [], 'fight_area', ['fight_area'], ['spawn', 'load', 'walk', 'fight_area'],
                      ['load', 'spawn', 'walk', 'fight_area', 'fight_area'], ['load', 'walk', 'fight_area']):
            rows[1] = dict(good, steps=steps)
            with self.assertRaises(chk.Malformed, msg=f'an ok sanctuary-walk row with steps {steps!r}'):
                chk.parse(lines(rows))
        # Review r1 of #470: another driver cannot carry an ok reach_fight_area row, even with the four steps.
        for driver in ('combat-run', 'slice-run'):
            rows[1] = dict(good, driver=driver)
            with self.assertRaises(chk.Malformed, msg=f'an ok reach_fight_area row driven by {driver}'):
                chk.parse(lines(rows))
        rows[1] = good
        rows[1] = dict(rows[1], steps=['load', 'spawn', 'walk'], result='notyet', stop=stop())
        chk.parse(lines(rows))

    def test_an_ok_phaselock_cast_row_needs_its_own_driver_and_its_two_steps(self):
        # Review r1 of #568: the Rust gate grades link 9 ok on the driver's own evidence; the checker accepts that row
        # only from phaselock-cast, with exactly the steps spawn and cast.
        rows = all_ok()
        self.assertEqual((rows[8]['driver'], rows[8]['steps']), ('phaselock-cast', ['spawn', 'cast']))
        chk.parse(lines(rows))
        for bad in (dict(rows[8], driver='combat-run'), dict(rows[8], steps=['spawn']), dict(rows[8], steps=['cast', 'spawn'])):
            changed = list(rows)
            changed[8] = bad
            with self.assertRaises(chk.Malformed, msg=str(bad)):
                chk.parse(lines(changed))
        rows[8] = dict(rows[8], steps=['spawn'], result='notyet', stop=stop())
        chk.parse(lines(rows))

    def test_a_link_without_a_driver_is_never_ok(self):
        rows = all_ok()
        rows[1] = dict(rows[1], driver='none')
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(rows))

    def test_host_play_passes_14_of_14_and_enforces_strict_steps(self):
        rows = all_ok()
        for r in rows:
            r['driver'] = 'host-play'
            r['harness'] = ['harness input: synthetic host fixture (PORT FIXTURE; UNVERIFIED)']
        parsed = chk.parse(lines(rows))
        self.assertEqual(chk.counts(parsed), {'ok': 14, 'notyet': 0, 'error': 0})
        self.assertTrue(chk.passes(parsed))

        # Link 2 (reach_fight_area) under host-play still requires exact ARRIVAL_STEPS.
        for bad_steps in (['load', 'spawn', 'walk'], ['fight_area'], ['load', 'spawn', 'walk', 'fight_area', 'extra']):
            broken = list(rows)
            broken[1] = dict(rows[1], steps=bad_steps)
            with self.assertRaises(chk.Malformed, msg=f'host-play link 2 steps {bad_steps!r}'):
                chk.parse(lines(broken))

        # Link 9 (phaselock_enemy) under host-play still requires exact CAST_STEPS.
        for bad_steps in (['spawn'], ['cast'], ['cast', 'spawn'], ['spawn', 'cast', 'extra']):
            broken = list(rows)
            broken[8] = dict(rows[8], steps=bad_steps)
            with self.assertRaises(chk.Malformed, msg=f'host-play link 9 steps {bad_steps!r}'):
                chk.parse(lines(broken))

        # Malformed harness field is rejected.
        broken = list(rows)
        broken[0] = dict(rows[0], harness='not-a-list')
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(broken))
        broken[0] = dict(rows[0], harness=[123])
        with self.assertRaises(chk.Malformed):
            chk.parse(lines(broken))

        # Failures and notyet under host-play fail the gate and are counted.
        failed = list(rows)
        failed[2] = row(3, 'notyet', driver='host-play', stop=stop('synthetic notyet', 'Native.X', 'SLICE_GATE.md'))
        failed[4] = row(5, 'notyet', driver='host-play', blocked_by='kill_enemy',
                        stop=stop('synthetic notyet', 'Native.X', 'SLICE_GATE.md'))
        parsed_fail = chk.parse(lines(failed))
        self.assertEqual(chk.counts(parsed_fail), {'ok': 12, 'notyet': 2, 'error': 0})
        self.assertFalse(chk.passes(parsed_fail))

        # past-errors grading never passes even with 14 ok host-play rows.
        past = [dict(r, grading='past-errors') for r in rows]
        self.assertFalse(chk.passes(chk.parse(lines(past))))


class Main(unittest.TestCase):
    def run_main(self, rows, *extra):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'rows.jsonl'
            path.write_text('\n'.join(rows) + '\n', encoding='utf-8')
            out, err = io.StringIO(), io.StringIO()
            md, js = Path(d) / 't.md', Path(d) / 's.json'
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = chk.main([str(path), '--markdown', str(md), '--json', str(js), *extra])
            files = (md.read_text(encoding='utf-8'), json.loads(js.read_text(encoding='utf-8'))) if code != 2 else None
            return code, out.getvalue(), err.getvalue(), files

    def test_exit_codes_and_outputs(self):
        code, out, _, (md, summary) = self.run_main(lines(all_ok()))
        self.assertEqual(code, 0)
        self.assertIn('GATE PASS', out)
        self.assertIn('ok 14, notyet 0, error 0 of 14', md)
        self.assertEqual(summary['counts'], {'ok': 14, 'notyet': 0, 'error': 0})
        self.assertTrue(summary['pass'])
        rows = all_ok()
        rows[9] = row(10, 'error', stop=stop('unbound | native', 'A|B'))
        code, out, _, (md, summary) = self.run_main(lines(rows))
        self.assertEqual(code, 1)
        self.assertIn('GATE NOT PASSED', out)
        self.assertIn('A\\|B', md, 'a pipe in a cell is escaped')
        self.assertFalse(summary['pass'])
        code, _, err, _ = self.run_main(lines(all_ok()[:3]))
        self.assertEqual(code, 2)
        self.assertIn('3 rows', err)


if __name__ == '__main__':
    unittest.main()
