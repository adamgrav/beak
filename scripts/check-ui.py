"""Run upstream checks with Beak's vendored UI overlaid on Blood 0.0.30.

All changes, including the test instrumentation, are confined to a temporary
checkout. Use --stock-tests to see the original weight and input assumptions.
"""
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
import_ui = runpy.run_path(str(ROOT / 'scripts/import-ui.py'))['copy_ui']


def check_preparation(upstream, source):
    """Guard every difference in the prepared loop and preserve the ordinary turn."""
    def turn(text, name):
        start = text.index(f'pub fn Runner.{name}<')
        return text[start:text.index('\n}\n', start) + 2]

    original = turn(upstream.read_text(), 'next')
    expected = original.replace('Runner.next<', 'Runner.next_prepared<').replace(
        '    draw: |WinId,', '    prepare: |mut S, mut ui.app.Runner<WinId, Msg>| -> (),\n    draw: |WinId,'
    ).replace(
        '                r.reconcile_windows()',
        '                let seq = r.next_win_seq\n'
        '                r.reconcile_windows()\n'
        '                if seq != r.next_win_seq { prepare(mut state, mut r) }'
    )
    expected = expected.replace(
        'draw: |WinId, S, mut ui.View<Msg>| -> ()', 'renderer: ui.app.Renderer<WinId, S, Msg>'
    ).replace(
        """                let leased = r.take_slot(slot)
                if move leased is .Some(lw) {
                    defer r.restore_slot(slot, move lw)
                    draw(wid, state, mut lw.session.scene.draft)
                }""", '                (renderer.draw)(wid, state, mut r.live[slot].session.scene.draft)'
    ).replace('r.end_on_any(slot, move sink)', 'r.end_on_prepared(slot, move sink)')
    actual = source.read_text()
    if turn(actual, 'next') != original or turn(actual, 'next_prepared') != expected:
        raise SystemExit('Unexpected change in the prepared or ordinary runner')


def check_image_limit(base):
    """The pressure tests must actually fill the upstream image table."""
    import re
    header = Path('ui/ui_host_abi.h')
    tests = ROOT / 'packages/beak/src/diagram_hover_tests.blood'
    limit = re.search(r'METAL_IMAGE_SLOTS: u64 = (\d+)', tests.read_text())
    for directory in (base, ROOT / 'vendor'):
        host = re.search(r'#define UI_MAX_IMAGES\s+(\d+)u', (directory / header).read_text())
        if not limit or not host or limit[1] != host[1]:
            raise SystemExit('Run the image pressure tests at the Metal image limit')


def verify(checkout, raw):
    with tempfile.TemporaryDirectory(prefix='beak-ui-') as tmp:
        base = Path(tmp) / 'baseline'
        import_ui(checkout, base)
        runner = Path('ui.app/runner.blood')
        check_preparation(base / runner, ROOT / 'vendor' / runner)
        check_image_limit(base)
        # Compare partial accessibility updates, including duplicate ids,
        # with a list model. The adapter has no window or event loop here.
        order = Path(tmp) / 'a11y-order'
        subprocess.run(['/usr/bin/clang', '-O2', '-fobjc-arc', '-framework', 'Cocoa',
                        '-I', ROOT / 'vendor/ui/mac', ROOT / 'scripts/a11y-order.m',
                        '-o', order], check=True)
        subprocess.run([order], check=True)
        work = Path(tmp) / 'blood'
        work.mkdir()
        with subprocess.Popen(['git', '-C', checkout, 'archive', 'HEAD'],
                              stdout=subprocess.PIPE) as archive:
            subprocess.run(['tar', '-x', '-C', work], stdin=archive.stdout, check=True)
        if archive.returncode:
            raise SystemExit('Could not export Blood')
        subprocess.run(['git', 'init', '-q', work], check=True)

        for file in base.rglob('*'):
            if not file.is_file():
                continue
            path = file.relative_to(base)
            new = (ROOT / 'vendor' / path).read_bytes()
            if new == file.read_bytes():
                continue
            dest = work.joinpath('pkg', *path.parts[0].split('.'), *path.parts[1:])
            if dest.read_bytes() != file.read_bytes():
                raise SystemExit(f'Unexpected upstream file for {path}')
            dest.write_bytes(new)

        ui_tests = ['mac_smoke', 'quick_wins', 's_tier_input', 'step', 'interaction',
                 'gpu/paint_rect', 'gpu/paint_text', 'mac/metal_text_clip', 'gpu_abi',
                 'a11y', 'scope', 'slab/memo', 'routing/on_click', 'routing/wheel_ease',
                 'routing/input_handler', 'app/runner_internal', 'slab/field_stops', 'field/bidi_offsets']
        vt_tests = ['encode', 'dcs', 'osc_ext', 'kitty_graphics', 'ops_m2']
        tests = [f'pkg/ui/{name}_tests.blood' for name in ui_tests]
        tests.extend(f'pkg/vt/{name}_tests.blood' for name in vt_tests)
        runner_tests = work / 'pkg/ui/app/runner_internal_tests.blood'
        with runner_tests.open('a') as f:
            f.write('\n' + (ROOT / 'scripts/wheel-tests.blood').read_text())
        if not raw:
            check_mask(work)
            check_weighted_letters(work)
            check_group_clips(work)
        env = dict(os.environ, BLOOD_DB=str(Path(tmp) / "db"))
        failed = []
        if not raw:
            tests.append('pkg/ui/gpu/encode.blood')
        for test in tests:
            print(test, flush=True)
            result = subprocess.run(['blood', 'test', test], cwd=work, env=env)
            if result.returncode:
                failed.append(test)
        if failed:
            raise SystemExit(f'Failed UI or terminal tests {failed}')


def check_mask(work):
    # Beak's accessible dividers add a fourteenth input kind. Retain the
    # upstream round trips and the rejection of every unknown high bit.
    file = work / 'pkg/ui/routing/input_handler_tests.blood'
    text = file.read_text()
    if text.count('0x1FFFu16') != 2 or text.count('        .with(.Wheel)') != 1:
        raise ValueError('Check the input mask against upstream')
    text = text.replace('0x1FFFu16', '0x3FFFu16').replace(
        '        .with(.Wheel)', '        .with(.Wheel).with(.Adjust)'
    ).replace(
        '    assert ui.InputMask.empty().is_empty()',
        '    assert ui.InputMask.of(.Adjust).bits() == 0x2000u16\n'
        '    assert ui.InputMask.from_bits(0x4000u16) is .None\n'
        '    assert ui.InputMask.from_bits(0x8000u16) is .None\n'
        '    assert ui.InputMask.empty().is_empty()'
    )
    file.write_text(text)


def check_group_clips(work):
    # Recompute every reused clip in the disposable toolkit. The four lanes
    # include packed integers, so compare the bits even for NaNs.
    src = work / 'pkg/ui/gpu/paint_text.blood'
    text = src.read_text()
    at = '            run.clip = encoded'
    if text.count(at) != 1:
        raise ValueError('Check the text group clip cache against upstream')
    text = text.replace(at, '''            let again = apply_run_clip_and_band(run, run_clip, run_r, run_band, mut fb, scale * it.scale, it.run_style, scale_y * it.scale)
            matched_group_clip((run.align | extra) == again.align)
            for lane in 0u64..4u64 {
                matched_group_clip(std.simd.f32x4.to_array(encoded)[lane].to_bits() == std.simd.f32x4.to_array(again.clip)[lane].to_bits())
            }
            run.clip = encoded''')
    src.write_text(text + '\npriv fn matched_group_clip(ok: bool) requires ok { () }\n')


def checked_glyphs(text):
    # In the disposable toolkit only, emit the same run both ways. Compare
    # every byte, including subpixel placement, colors, UVs and clip indices.
    at = '        *out_count += f->count;'
    if text.count(at) != 1:
        raise ValueError('Check the glyph replay path against upstream')
    return text.replace(at, '''        GlyphInst expected[32];
        if (!f->count || f->count > 32) abort();
        memcpy(expected, out, f->count * sizeof(*out));
        f->simple = false;
        bool ok = emit_flat_line(m, f, origin_x_pt, baseline_y_pt, shift_px, loose,
                                 col, weight, clip_ix, out_glyphs, out_count);
        f->simple = true;
        if (!ok || *out_count != start + f->count ||
            memcmp(expected, (GlyphInst *)out_glyphs->items + start, f->count * sizeof(*out))) abort();
        for (uint32_t j = start; j < *out_count; j++)
            if (glyph_textures(out_glyphs)[j] != 0u) abort();''')


def check_weighted_letters(work):
    # Keep the upstream emoji pixel, alpha and repeat-frame checks. Count
    # uploads separately so a reused emoji cannot hide a new monochrome shape.
    metal = work / 'pkg/ui/mac/metal_mac.m'
    s = metal.read_text()
    s = s.replace('uint64_t                   glyph_uploads;',
                  'uint64_t                   glyph_uploads;\n    uint64_t test_color_uploads;')
    s = s.replace('m->glyph_uploads++;',
                  'm->glyph_uploads++;\n    if (is_color) m->test_color_uploads++;')
    s = s.replace('uint64_t ui_metal_test_glyph_uploads(',
                  'uint64_t beak_color_uploads(UiMetal *m) { return m->test_color_uploads; }\n'
                  'uint64_t ui_metal_test_glyph_uploads(')
    metal.write_text(checked_glyphs(s))

    smoke = work / 'pkg/ui/mac/smoke_mac.m'
    s = smoke.read_text()
    start = s.index('    // 3. Recolor the run')
    end = s.index('    if (ok) {', start)
    parts = s[start:end].split('ui_metal_test_glyph_uploads(m) == up1;')
    if len(parts) != 4:
        raise SystemExit('Unexpected upstream emoji test')
    modified = '''    extern uint64_t beak_color_uploads(UiMetal *);
    const uint64_t colors = beak_color_uploads(m);
    ok = ok && colors >= 4u && colors < up1;
    // Each new weight uploads the monochrome glyphs just once.
''' + parts[0][parts[0].index('    tr.rgba'):]
    for n, part in zip((1, 2, 2), parts[1:]):
        modified += ('beak_color_uploads(m) == colors && '
                     f'ui_metal_test_glyph_uploads(m) == up1 + {n}u * (up1 - colors);' + part)
    s = s[:start] + modified + s[end:]
    smoke.write_text(s.replace('up_big == up1 + 1u', 'up_big == up1 + 2u * (up1 - colors) + 1u'))

    # The same ink on two backgrounds should remain balanced. White should
    # be heavier than black when macOS font smoothing is enabled.
    checks = work / 'pkg/ui/quick_wins_tests.blood'
    s = checks.read_text()
    old = "            assert ratio >= 0.94 && ratio <= 1.06\n        }"
    new = """            assert ratio >= 0.94 && ratio <= 1.16
        }
        assert lod_white / dol_black >= 1.10
        assert dol_faint / lod_faint >= 0.94 && dol_faint / lod_faint <= 1.06"""
    if s.count(old) != 1:
        raise SystemExit('Unexpected upstream polarity test')
    checks.write_text(s.replace(old, new))


if __name__ == '__main__':
    if len(sys.argv) not in (2, 3) or len(sys.argv) == 3 and sys.argv[2] != '--stock-tests':
        raise SystemExit('usage: python3 scripts/check-ui.py /path/to/blood [--stock-tests]')
    verify(Path(sys.argv[1]).resolve(), '--stock-tests' in sys.argv)
