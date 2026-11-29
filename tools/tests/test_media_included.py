"""The one GStreamer manifest both platforms list their codecs from, and the build's plank."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'dist/macos'))
import collection_media_runtime as media  # noqa: E402

MANIFEST = tomllib.loads((ROOT / 'tools' / 'ci' / 'media_included.toml').read_text())


class ManifestTests(unittest.TestCase):
    def test_the_player_set_is_the_one_the_closure_review_names(self):
        # The native app profiles keep their own reviewed set; the runtime's is the manifest's,
        # and it may not lose a plugin the app flow still names.
        full = (set(MANIFEST['plugins']['player']) | set(MANIFEST['plugins']['decoders']) |
                set(MANIFEST['plugins']['render']) | set(MANIFEST['plugins']['music']))
        self.assertLessEqual(media.PLUGINS, full)
        self.assertEqual(media.TILOLANG_PLUGINS, {f'libgst{name}.dylib' for name in full})
        self.assertEqual(media.TILOLANG_LIBRARIES, set(MANIFEST['libraries']['macos']))

    def test_a_mac_runtime_carries_no_encoder_or_gpl_plugin(self):
        refused = ('libav', 'x264', 'x265', 'rav1e', 'svtav1', 'lame', 'aom', 'openh264',
                   'theoraenc', 'vorbisenc', 'opusenc', 'flacenc')
        for name in MANIFEST['plugins']['player'] + MANIFEST['plugins']['decoders'] + \
                MANIFEST['plugins']['render'] + MANIFEST['plugins']['music']:
            self.assertFalse(name.startswith(refused), name)
        for name in MANIFEST['libraries']['macos']:
            self.assertFalse(any(token in name for token in
                                 ('x264', 'x265', 'theoraenc', 'vorbisenc', 'openh264', 'aom',
                                  'rav1e', 'svtav1')), name)

    def test_linux_checks_the_same_codecs(self):
        # The OS image's element check is the Linux half of the same list: each decoder it names
        # is an element of a plugin the manifest builds, so the two platforms cannot drift.
        spec = importlib.util.spec_from_file_location(
            'image_smoke', ROOT / 'tools' / 'ci' / 'image_smoke.py')
        image_smoke = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(image_smoke)
        for plugin, element in MANIFEST['linux']['software_decoders'].items():
            self.assertIn(element, image_smoke.GST_ELEMENTS, element)
            self.assertIn(plugin, MANIFEST['plugins']['decoders'], plugin)

    def test_no_source_is_a_host_package(self):
        # The runtime's GStreamer comes from these tarballs alone: no Homebrew bottle, whose
        # dependency closure is what drifted.
        for source in MANIFEST['sources']:
            self.assertNotIn('homebrew', source['url'].lower(), source['name'])
            self.assertNotIn('bottle', source['url'].lower(), source['name'])

    def test_every_source_is_pinned_by_a_sha256(self):
        for source in MANIFEST['sources']:
            self.assertRegex(source['sha256'], r'^[0-9a-f]{64}$', source['name'])
            self.assertTrue(source['url'].startswith('https://'), source['name'])
            self.assertIn(source['archive'], {'tar.xz', 'tar.gz'}, source['name'])
        names = [source['name'] for source in MANIFEST['sources']]
        self.assertEqual(len(names), len(set(names)))


if __name__ == '__main__':
    unittest.main()
