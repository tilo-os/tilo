#!/usr/bin/env python3
"""Exercise actual private cohort assembly namespaces without compiling apps."""
import importlib.util
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from types import SimpleNamespace
from pathlib import Path

SOURCE = Path(__file__).with_name('assemble-app-runtime.py')
SPEC = importlib.util.spec_from_file_location('assemble_runtime', SOURCE)
ASSEMBLER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ASSEMBLER)


def authored_app(repo, name, pins=()):
    """One app of a throwaway source graph, as the runtime graph reads it."""
    directory = repo / 'apps' / name
    directory.mkdir(parents=True)
    (directory / 'Cargo.toml').write_text(f'[package]\nname = "{name}"\n')
    required = ('optional-runtimes = [' + ', '.join(f'"{pin}"' for pin in pins) + ']\n'
                if pins else '')
    (directory / 'tilo-app.toml').write_text(
        f'[package]\nid = "so.tilo.{name}"\nname = "{name.title()}"\n'
        f'runtime = "tilo-runtime/2026.07"\n{required}\n[entrypoint]\nbin = "bin/{name}"\n')


def native_graph(directory, names=('discord', 'notes')):
    """A throwaway source graph of native apps, with this checkout's profiles: the
    checkout itself may author none, every app of it a tilolang package."""
    repo = Path(directory) / 'repo'
    repo.mkdir(parents=True, exist_ok=True)
    for name in names:
        authored_app(repo, name)
    shutil.copy(SOURCE.parents[2] / 'Cargo.toml', repo / 'Cargo.toml')
    return repo


class SourceMembership(unittest.TestCase):
    def test_the_signed_membership_is_exactly_the_cohort(self):
        with tempfile.TemporaryDirectory(prefix='source-membership-') as name:
            destination = Path(name) / 'system-app-cohort.json'
            ASSEMBLER.source_membership(destination, 'ab' * 32,
                                        ['so.tilo.z', 'so.tilo.a'])
            self.assertEqual(json.loads(destination.read_text()), {
                'schema': 1, 'source_inventory': 'ab' * 32,
                'apps': ['so.tilo.a', 'so.tilo.z'],
            })
            with self.assertRaisesRegex(ValueError, 'invalid source inventory'):
                ASSEMBLER.source_membership(destination, 'unbound', ['so.tilo.a'])

    def test_duplicate_or_empty_membership_is_not_signed(self):
        with tempfile.TemporaryDirectory(prefix='source-membership-') as name:
            destination = Path(name) / 'system-app-cohort.json'
            with self.assertRaisesRegex(ValueError, 'empty, oversized or duplicated'):
                ASSEMBLER.source_membership(destination, 'ab' * 32, [])
            with self.assertRaisesRegex(ValueError, 'empty, oversized or duplicated'):
                ASSEMBLER.source_membership(destination, 'ab' * 32,
                                            ['so.tilo.duplicate', 'so.tilo.duplicate'])
            self.assertFalse(destination.exists())


class RuntimeEngines(unittest.TestCase):
    def test_listed_engines_are_signed_beside_the_toolkit(self):
        with tempfile.TemporaryDirectory(prefix='runtime-engines-') as name:
            directory = Path(name)
            (directory / 'libtilo_typst_engine.so').write_bytes(b'\x7fELF engine')
            (directory / 'runtime-engines').write_text('libtilo_typst_engine.so\n')
            self.assertEqual(ASSEMBLER.runtime_engines(directory),
                             [directory / 'libtilo_typst_engine.so'])
            (directory / 'runtime-engines').write_text('')
            self.assertEqual(ASSEMBLER.runtime_engines(directory), [])

    def test_a_missing_list_or_library_refuses_the_sdk(self):
        with tempfile.TemporaryDirectory(prefix='runtime-engines-') as name:
            directory = Path(name)
            with self.assertRaisesRegex(ValueError, 'no runtime engine list'):
                ASSEMBLER.runtime_engines(directory)
            (directory / 'runtime-engines').write_text('libtilo_typst_engine.so\n')
            with self.assertRaisesRegex(ValueError, 'not a built library'):
                ASSEMBLER.runtime_engines(directory)
            (directory / 'runtime-engines').write_text('../libc.so.6\n')
            with self.assertRaisesRegex(ValueError, 'not a built library'):
                ASSEMBLER.runtime_engines(directory)


class RuntimeEnginePaths(unittest.TestCase):
    def test_engine_list_cannot_select_a_library_outside_the_build_directory(self):
        with tempfile.TemporaryDirectory() as name:
            parent = Path(name)
            directory = parent / 'build'
            directory.mkdir()
            external = parent / 'liboutside.so'
            external.write_bytes(b'outside library')
            for entry in ('../liboutside.so', str(external), 'nested/liboutside.so'):
                with self.subTest(entry=entry):
                    (directory / 'runtime-engines').write_text(entry + '\n')
                    (directory / 'nested').mkdir(exist_ok=True)
                    (directory / 'nested/liboutside.so').write_bytes(b'nested library')
                    with self.assertRaisesRegex(ValueError, 'not a built library'):
                        ASSEMBLER.runtime_engines(directory)


class NativeClosure(unittest.TestCase):
    def make_binaries(self, directory):
        leaf = directory / 'leaf.c'
        leaf.write_text('int leaf(void) { return 7; }\n')
        bridge = directory / 'bridge.c'
        bridge.write_text('extern int leaf(void); int bridge(void) { return leaf(); }\n')
        app = directory / 'app.c'
        app.write_text('#include <stdio.h>\nextern int bridge(void); '
                       'int main(void) { printf("%d", bridge()); return 0; }\n')
        commands = [
            ['cc', '-shared', '-fPIC', str(leaf), '-Wl,-soname,libleaf.so',
             '-o', str(directory / 'libleaf.so')],
            ['cc', '-shared', '-fPIC', str(bridge), '-L' + str(directory),
             '-lleaf', '-Wl,-soname,libbridge.so', '-o', str(directory / 'libbridge.so')],
            ['cc', str(app), '-L' + str(directory), '-lbridge',
             '-Wl,-rpath-link,' + str(directory), '-o', str(directory / 'app')],
        ]
        for command in commands:
            subprocess.run(command, check=True, capture_output=True)
        return directory / 'app'

    def test_app_only_transitive_native_dependencies_are_collected(self):
        with tempfile.TemporaryDirectory(prefix='native-closure-') as name:
            directory = Path(name)
            app = self.make_binaries(directory)
            environment = dict(os.environ, LD_LIBRARY_PATH=str(directory))
            paths = ASSEMBLER.native_dependencies([app], environment)
            self.assertIn(directory / 'libbridge.so', paths)
            self.assertIn(directory / 'libleaf.so', paths)
            self.assertTrue(any(path.name == 'libc.so.6' for path in paths))
            (directory / 'libleaf.so').unlink()
            with self.assertRaisesRegex(ValueError, 'unresolved native dependencies'):
                ASSEMBLER.native_dependencies([app], environment)

    def test_verifier_refuses_host_fallback_for_real_elf_dependencies(self):
        with tempfile.TemporaryDirectory(prefix='native-closure-') as name:
            directory = Path(name)
            app = self.make_binaries(directory)
            paths = ASSEMBLER.native_dependencies(
                [app], dict(os.environ, LD_LIBRARY_PATH=str(directory)))
            bundle = directory / 'bundle'
            lib = bundle / 'lib'
            lib.mkdir(parents=True)
            # As tilo-runtime-bundle signs them: each library at the top of
            # lib/, the loader (executable) there and at its interpreter path.
            for path in paths:
                shutil.copy(path, lib / path.name)
                if path.name.startswith('ld-linux'):
                    loader = lib / str(path).lstrip('/')
                    loader.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy(path, loader)
            # Small real ELF stand-ins meet the SDK name contract without Rust
            # compilation; the application's actual DT_NEEDED is the subject.
            for name in ('libruntime_dylib.so', 'libstd-fixture.so'):
                shutil.copyfile(directory / 'libbridge.so', lib / name)
            command = ['bash', str(SOURCE.parents[1] / 'scripts/verify-runtime-bundle-closure.sh'),
                       str(bundle), str(app)]
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            (lib / 'libc.so.6').unlink()
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('signed runtime is missing libc.so.6', result.stderr)


class AssemblyNamespaces(unittest.TestCase):
    def test_each_assembly_namespace_is_told_the_cohort_it_ships(self):
        with tempfile.TemporaryDirectory(prefix='assembly-test-') as directory:
            stage = Path(directory)
            for packaging in (False, True):
                with self.subTest(packaging=packaging):
                    argv = ASSEMBLER.namespace_command(SOURCE.parents[2], stage, stage,
                                                       'thin-app', packaging=packaging,
                                                       cohort='notes,terminal')
                    self.assertEqual(argv[argv.index('--cohort') + 1], 'notes,terminal')

    def test_the_images_font_seed_stays_readable_in_the_private_namespace(self):
        with tempfile.TemporaryDirectory(prefix='assembly-test-') as directory:
            stage = Path(directory)
            seed = stage / 'font-artifacts'
            seed.mkdir()
            with patch.object(ASSEMBLER, 'FONT_SEED', seed):
                argv = ASSEMBLER.namespace_command(SOURCE.parents[2], stage, stage,
                                                   'thin-app')
            self.assertEqual(argv[argv.index(str(seed)) - 1], '--ro-bind')
            with patch.object(ASSEMBLER, 'FONT_SEED', stage / 'missing'):
                argv = ASSEMBLER.namespace_command(SOURCE.parents[2], stage, stage,
                                                   'thin-app')
            self.assertNotIn(str(stage / 'missing'), argv)

    def test_the_images_font_seed_prepares_the_catalog_without_a_network(self):
        # The assembly replaces /usr/share/tilo for its pins, so the image's
        # seed has to be bound back: the namespace has no network to fetch a
        # font with once the runtime bundle prepares its catalog.
        if not ASSEMBLER.FONT_SEED.is_dir():
            self.skipTest('this host carries no Tilo image font seed')
        repo = SOURCE.parents[2]
        with tempfile.TemporaryDirectory(prefix='assembly-seed-') as directory:
            stage = Path(directory)
            argv = ASSEMBLER.namespace_command(repo, stage, stage, 'thin-app')
            inside = argv.index('python3')
            script = (
                "import pathlib, subprocess, sys\n"
                f"stage = pathlib.Path({str(stage)!r})\n"
                f"seed = pathlib.Path({str(ASSEMBLER.FONT_SEED)!r})\n"
                "assert seed.is_dir(), 'the font seed is not in the namespace'\n"
                "subprocess.run([sys.executable, "
                f"{str(repo / 'tools/font-catalog.py')!r}, 'prepare', "
                f"{str(repo / 'crates/ui/ui-core/assets/fonts')!r}, "
                "str(stage / 'work/fonts'), '--scope', 'product', "
                "'--cache', str(stage / 'work/font-cache')], check=True)\n"
                "assert (stage / 'work/fonts/manifest.toml').is_file()\n"
            )
            result = subprocess.run(argv[:inside] + ['python3', '-c', script],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_builder_temporary_directory_cannot_escape_private_stage(self):
        with tempfile.TemporaryDirectory(prefix='assembly-test-') as directory:
            stage = Path(directory)
            # Generate the inputs normally before entering the packaging stage.
            ASSEMBLER.namespace_command(SOURCE.parents[2], stage, stage, 'thin-app')
            argv = ASSEMBLER.namespace_command(SOURCE.parents[2], stage,
                                               stage, 'thin-app', packaging=True)
            inside = argv.index('python3')
            result = subprocess.run(argv[:inside] + ['mktemp', '-d'],
                                    env=dict(os.environ, TMPDIR='/usr/bin'),
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(result.stdout.strip().startswith('/tmp/'), result.stdout)

    def test_generated_pin_stage_becomes_readonly_for_the_normal_installer(self):
        with tempfile.TemporaryDirectory(prefix='assembly-test-') as directory:
            stage = Path(directory)
            argv = ASSEMBLER.namespace_command(SOURCE.parents[2], stage,
                                                stage, 'thin-app')
            inside = argv.index('python3')
            generated = subprocess.run(argv[:inside] + ['python3', '-c',
                "from pathlib import Path; Path('/usr/share/tilo/runtime-bundle-publisher.hex').write_text('11'*32)"],
                capture_output=True, text=True)
            self.assertEqual(generated.returncode, 0, generated.stderr)
            argv = ASSEMBLER.namespace_command(SOURCE.parents[2], stage,
                                               stage, 'thin-app', packaging=True)
            inside = argv.index('python3')
            script = (
                "import os,pathlib; p=pathlib.Path('/usr/share/tilo/runtime-bundle-publisher.hex'); "
                "assert p.read_text()=='11'*32; assert p.stat().st_uid==0; "
                "assert p.stat().st_mode & 0o022 == 0; "
                "assert os.statvfs(p).f_flag & os.ST_RDONLY; "
                "assert pathlib.Path('/usr/share/tilo').stat().st_uid==0; "
                "a=pathlib.Path('/usr/share/tilo/app-publisher.hex'); "
                "a.write_text('22'*32); assert a.read_text()=='22'*32"
            )
            result = subprocess.run(argv[:inside] + ['python3', '-c', script],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_permissive_umask_preserves_immutable_public_pin_modes(self):
        previous = os.umask(0o002)
        try:
            self.test_generated_pin_stage_becomes_readonly_for_the_normal_installer()
        finally:
            os.umask(previous)

    def test_selected_app_uses_the_same_catalogue_and_rejects_escape(self):
        with tempfile.TemporaryDirectory() as directory:
            self.selected_app_uses_the_same_catalogue(native_graph(directory))

    def selected_app_uses_the_same_catalogue(self, repo):
        rows = ASSEMBLER.applications(repo)
        selected = ASSEMBLER.named_applications(repo, None, 'discord')
        self.assertEqual(len(selected), 1)
        self.assertIn((selected[0]['package'], selected[0]['binary'], selected[0]['release']), rows)
        self.assertEqual(selected[0]['package'], 'discord')
        for invalid in ('../poker', 'poker/..', 'not-a-real-app'):
            with self.assertRaises(ValueError):
                ASSEMBLER.named_applications(repo, None, invalid)

    def test_complete_cohort_ships_each_app_once_without_restamping_versions(self):
        with tempfile.TemporaryDirectory(prefix='cohort-pack-') as directory:
            stage = Path(directory)
            (stage / 'work').mkdir()
            (stage / 'work/runtime-version').write_text('2026.07+native.' + 'a' * 32)
            repo = native_graph(directory)
            cohort = ','.join(entry['dir']
                              for entry in ASSEMBLER.named_applications(repo, None))
            args = SimpleNamespace(repo=repo, target_dir=stage, stage=stage,
                                   profile='thin-app', app=None, cohort=cohort,
                                   plan=None, app_plan=None)
            with patch.object(ASSEMBLER, 'run') as run:
                ASSEMBLER.package_inside(args)
            environment = run.call_args.kwargs['env']
            # The installed tree is the only copy: no second archive per app.
            self.assertNotIn('COHORT_TAPP_DIR', environment)
            self.assertNotIn('TAPP_OUT', environment)
            self.assertNotIn('APP_VERSION', environment)
            self.assertNotIn('VERSION_OVERRIDE', environment)
            # The cohort names what ships, so a leftover binary cannot join it.
            self.assertEqual(environment['COHORT_APPS'], cohort.replace(',', ' '))
            self.assertEqual(int(environment['REQUIRE_MIN']), cohort.count(',') + 1)
            args.app = 'discord'
            args.cohort = 'discord'
            with patch.object(ASSEMBLER, 'run') as run:
                ASSEMBLER.package_inside(args)
            self.assertNotIn('COHORT_TAPP_DIR', run.call_args.kwargs['env'])
            self.assertEqual(run.call_args.kwargs['env']['COHORT_APPS'], 'discord')

    def test_catalogue_uses_all_native_manifests_and_one_release(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = native_graph(directory)
            rows = ASSEMBLER.applications(repo)
            self.assertEqual(len(rows), len(list((repo / 'apps').glob('*/tilo-app.toml'))))
            self.assertEqual({row[2] for row in rows}, {'tilo-runtime/2026.07'})
            manifest = repo / 'apps/notes/tilo-app.toml'
            manifest.write_text(manifest.read_text().replace('2026.07', '2026.10'))
            with self.assertRaisesRegex(ValueError, 'one authored toolkit release'):
                ASSEMBLER.applications(repo)

    def test_a_source_of_only_tilolang_packages_bakes_the_release_its_plan_names(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertEqual(ASSEMBLER.applications(native_graph(directory, names=())), [])
        plan = {'catalog': [{'runtime': 'tilo-runtime/2026.07'}, {'runtime': 'tilo-runtime/2026.07'}]}
        self.assertEqual(ASSEMBLER.toolkit_release([], plan), '2026.07')
        with self.assertRaisesRegex(ValueError, 'one authored toolkit release'):
            ASSEMBLER.toolkit_release([], None)
        with self.assertRaisesRegex(ValueError, 'one authored toolkit release'):
            ASSEMBLER.toolkit_release([], {'catalog': [{'runtime': 'tilo-runtime/2026.07'},
                                                      {'runtime': 'tilo-runtime/2026.10'}]})


class EngineRuntimeShips(unittest.TestCase):
    """An app ships with the runtime builds it requires or not at all: the
    Browser brings its engine, and an engine nobody can supply costs the app,
    never the cohort."""
    PUBLISHER = 'ab' * 32
    ENGINE = 'tilo-runtime/2026.10.23-chromium'

    def fixture(self, directory):
        root = Path(directory)
        stage = root / 'stage'
        (stage / 'tree/usr/lib/tilo-runtime').mkdir(parents=True)
        (stage / 'tree/usr/share/tilo').mkdir(parents=True)
        (stage / 'work').mkdir()
        tool = root / 'bundle'
        tool.write_text('#!/bin/sh\necho "  publisher: ed25519:%s"\n' % self.PUBLISHER)
        tool.chmod(0o755)
        return stage, tool

    def bundle(self, root, version):
        (root / version).mkdir(parents=True)
        (root / version / 'bundle.toml').write_text(f'version = "{version}"\n')
        (root / version / 'lib').mkdir()
        (root / version / 'lib/tilo-chromium-host').write_text(version)

    def graph(self, directory, apps):
        """An authored source graph: {app directory: the runtimes it requires}."""
        repo = Path(directory) / 'repo'
        for name, pins in apps.items():
            authored_app(repo, name, pins)
        return repo

    def pinned(self):
        return ASSEMBLER.engine_pins(SOURCE.parents[2])

    def test_the_browser_pins_exactly_the_engine_the_source_names(self):
        source = (SOURCE.parents[2] / 'crates/engines/tilo-webview/src/chromium/runtime.rs').read_text()
        version = re.search(r'pub const RUNTIME_REF: &str = "([^"]+)";', source).group(1)
        self.assertEqual(self.pinned(), [version])

    def test_a_host_bundle_of_the_pinned_version_ships_in_the_layer_and_is_trusted(self):
        with tempfile.TemporaryDirectory() as directory:
            stage, tool = self.fixture(directory)
            host = Path(directory) / 'host'
            version = self.pinned()[0].split('/', 1)[1]
            self.bundle(host, version)
            self.bundle(host, '2026.10.2-chromium')
            sources, unavailable = ASSEMBLER.engine_sources(
                SOURCE.parents[2], stage, tool, roots=[host],
                fetch=lambda *_: self.fail('the host has it'))
            self.assertEqual(unavailable, {})
            ASSEMBLER.stage_engine_runtimes(stage, tool, sources)
            shipped = sorted(p.name for p in (stage / 'tree/usr/lib/tilo-runtime').iterdir())
            self.assertEqual(shipped, [version], 'only the pinned build, never the old ones')
            self.assertEqual((stage / 'tree/usr/share/tilo/browser-runtime-publisher.hex').read_text(),
                             self.PUBLISHER + '\n')

    def test_a_toolbox_build_also_looks_at_the_hosts_installed_engines(self):
        environ = {'XDG_DATA_HOME': '/data'}
        self.assertEqual(ASSEMBLER.host_runtime_roots(environ),
                         [Path('/data/tilo-runtime'), Path('/usr/lib/tilo-runtime')])
        self.assertEqual(ASSEMBLER.host_runtime_roots(environ, host_root=Path('/run/host'))[-1],
                         Path('/run/host/usr/lib/tilo-runtime'))

    def test_a_differently_versioned_signed_bundle_is_not_relabelled_by_its_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            stage, tool = self.fixture(directory)
            host = Path(directory) / 'host'
            version = self.pinned()[0].split('/', 1)[1]
            self.bundle(host, version)
            (host / version / 'bundle.toml').write_text('version = "older-engine"\n')
            sources, _ = ASSEMBLER.engine_sources(SOURCE.parents[2], stage, tool, roots=[host])
            with self.assertRaisesRegex(ValueError, 'different signed engine version'):
                ASSEMBLER.stage_engine_runtimes(stage, tool, sources)
            self.assertEqual(list((stage / 'tree/usr/lib/tilo-runtime').iterdir()), [])

    def test_the_registry_supplies_an_engine_this_host_does_not_install(self):
        with tempfile.TemporaryDirectory() as directory:
            stage, tool = self.fixture(directory)
            version = self.pinned()[0].split('/', 1)[1]
            asked = []

            def fetch(reference, destination):
                asked.append(reference)
                self.bundle(destination, version)
            sources, unavailable = ASSEMBLER.engine_sources(
                SOURCE.parents[2], stage, tool, roots=[], fetch=fetch)
            self.assertEqual(asked, self.pinned())
            self.assertEqual(unavailable, {})
            ASSEMBLER.stage_engine_runtimes(stage, tool, sources)
            self.assertTrue((stage / 'tree/usr/lib/tilo-runtime' / version / 'bundle.toml').is_file())

    def test_an_engine_no_host_and_no_registry_offers_costs_only_its_apps(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'notes': [], 'browser': [self.ENGINE]})
            stage, tool = self.fixture(directory)
            sources, unavailable = ASSEMBLER.engine_sources(
                repo, stage, tool, roots=[],
                fetch=lambda *_: 'app: no configured registry offers ' + self.ENGINE)
            self.assertEqual(sources, {})
            self.assertEqual(unavailable[self.ENGINE],
                             'app: no configured registry offers ' + self.ENGINE)
            cohort, left_out = ASSEMBLER.cohort_entries(repo, sources)
            self.assertEqual([entry['dir'] for entry in cohort], ['notes'])
            self.assertEqual([(entry['dir'], pins) for entry, pins in left_out],
                             [('browser', [self.ENGINE])])
            ASSEMBLER.stage_engine_runtimes(stage, tool, sources)
            self.assertEqual(list((stage / 'tree/usr/lib/tilo-runtime').iterdir()), [])
            self.assertFalse((stage / 'tree/usr/share/tilo/browser-runtime-publisher.hex').exists())

    def test_the_apps_that_need_a_registry_engine_stay_in_the_cohort(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'notes': [], 'browser': [self.ENGINE]})
            stage, tool = self.fixture(directory)

            def fetch(reference, destination):
                self.bundle(destination, self.ENGINE.split('/', 1)[1])
            sources, unavailable = ASSEMBLER.engine_sources(
                repo, stage, tool, roots=[], fetch=fetch)
            self.assertEqual(unavailable, {})
            cohort, left_out = ASSEMBLER.cohort_entries(repo, sources)
            self.assertEqual([entry['dir'] for entry in cohort], ['browser', 'notes'])
            self.assertEqual(left_out, [])

    def test_a_cohort_no_application_can_join_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'browser': [self.ENGINE]})
            with self.assertRaisesRegex(ValueError, 'no application in the cohort'):
                ASSEMBLER.cohort_entries(repo, {})

    def test_a_selected_app_ships_whatever_this_host_has(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'notes': [], 'browser': [self.ENGINE]})
            cohort, left_out = ASSEMBLER.cohort_entries(repo, {}, 'browser')
            self.assertEqual([entry['dir'] for entry in cohort], ['browser'])
            self.assertEqual(left_out, [])

    def test_a_malformed_pin_still_refuses_the_assembly(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'notes': [], 'wrong': ['chromium/2026.10.23']})
            with self.assertRaisesRegex(ValueError, 'invalid required runtime'):
                ASSEMBLER.engine_pins(repo)

    def test_the_build_leaves_out_the_apps_the_cohort_left_out(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'notes': [], 'browser': [self.ENGINE]})
            target = Path(directory) / 'target'
            (target / 'thin-app').mkdir(parents=True)
            (target / 'thin-app/notes').write_text('')
            cohort, _ = ASSEMBLER.cohort_entries(repo, {})
            args = SimpleNamespace(repo=repo, target_dir=target, profile='thin-app',
                                   features='')
            with patch.object(ASSEMBLER, 'run') as run:
                ASSEMBLER.prepare_applications(args, cohort)
            self.assertEqual(run.call_args.kwargs['env']['EXCLUDE_PACKAGES'], 'browser')

    def test_an_inside_assembly_ships_exactly_the_cohort_it_is_told(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.graph(directory, {'notes': [], 'browser': [self.ENGINE]})
            self.assertEqual([entry['dir'] for entry in ASSEMBLER.named_applications(repo, None)],
                             ['browser', 'notes'])
            self.assertEqual([entry['dir'] for entry in ASSEMBLER.named_applications(repo, 'notes')],
                             ['notes'])
            self.assertEqual([entry['dir'] for entry in
                              ASSEMBLER.named_applications(repo, 'notes,browser')],
                             ['browser', 'notes'])
            with self.assertRaisesRegex(ValueError, 'names an application twice'):
                ASSEMBLER.named_applications(repo, 'notes,notes')
            with self.assertRaisesRegex(ValueError, 'does not author'):
                ASSEMBLER.named_applications(repo, 'notes,ghost')
            with self.assertRaisesRegex(ValueError, 'names no authored application'):
                ASSEMBLER.named_applications(repo, '')
            with self.assertRaisesRegex(ValueError, 'outside the canonical runtime graph'):
                ASSEMBLER.named_applications(repo, 'notes', 'missing')


class PackagingBudgets(unittest.TestCase):
    """The per-app size budgets measure the thin-LTO release binaries; a cohort
    layer links without LTO, so packaging a package over its budget reports it
    instead of refusing the whole swap."""

    MANIFEST = ('[profile.release]\nlto = "fat"\n'
                '[profile.thin-app]\ninherits = "release"\nlto = false\n'
                '[profile.fast]\nlto = "thin"\n'
                '[profile.fast-child]\ninherits = "fast"\n')

    def repo(self, directory, manifest=MANIFEST):
        repo = Path(directory) / 'repo'
        authored_app(repo, 'notes')
        (repo / 'Cargo.toml').write_text(manifest)
        return repo

    def test_only_a_build_the_budgets_measure_enforces_them(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.repo(directory)
            self.assertEqual(ASSEMBLER.packaging_budget(repo, 'release', {}), 'enforce')
            self.assertEqual(ASSEMBLER.packaging_budget(repo, 'thin-app', {}), 'report')
            self.assertEqual(ASSEMBLER.packaging_budget(repo, 'dev', {}), 'report')
            self.assertEqual(ASSEMBLER.packaging_budget(repo, 'fast-child', {}), 'enforce')

    def test_a_cargo_lto_setting_or_the_callers_choice_names_the_budgets(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.repo(directory)
            self.assertEqual(
                ASSEMBLER.packaging_budget(repo, 'thin-app',
                                           {'CARGO_PROFILE_THIN_APP_LTO': 'thin'}),
                'enforce')
            self.assertEqual(
                ASSEMBLER.packaging_budget(repo, 'thin-app',
                                           {'CARGO_PROFILE_THIN_APP_LTO': 'off'}),
                'report')
            self.assertEqual(
                ASSEMBLER.packaging_budget(repo, 'release', {'TAPP_BUDGET': 'report'}),
                'report')

    def test_the_packaging_step_is_told_which_budgets_its_build_is_measured_by(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = self.repo(directory)
            target = Path(directory) / 'target'
            stage = Path(directory) / 'stage'
            (stage / 'work').mkdir(parents=True)
            (stage / 'work/runtime-version').write_text('2026.07\n')
            args = SimpleNamespace(repo=repo, target_dir=target, stage=stage,
                                   profile='thin-app', features='', app=None, cohort=None,
                                   plan=None, app_plan=None)
            with patch.object(ASSEMBLER, 'run') as run:
                ASSEMBLER.package_inside(args)
            self.assertEqual(run.call_args.kwargs['env']['TAPP_BUDGET'], 'report')
            with patch.dict(os.environ, {'CARGO_PROFILE_THIN_APP_LTO': 'thin'}), \
                    patch.object(ASSEMBLER, 'run') as run:
                ASSEMBLER.package_inside(args)
            self.assertEqual(run.call_args.kwargs['env']['TAPP_BUDGET'], 'enforce')


class TilolangPackages(unittest.TestCase):
    """The tilolang packages the image plans ship in a swap too, through the
    release's own packing, never a second one."""

    PLAN = {'apps': ['terminal'], 'tilolang': [
        {'app': 'tl-discussion', 'dir': 'apps/tl/discussion',
         'id': 'so.tilo.lang.discussion', 'version': '0.1.0',
         'runtime': 'tilolang/0.1.0+tilolang'},
        {'app': 'tl-notes', 'dir': 'apps/tl/notes',
         'id': 'so.tilo.notes', 'version': '0.1.0',
         'runtime': 'tilolang/0.1.0+tilolang'},
    ]}

    def test_the_source_plan_names_the_tilolang_packages_beside_their_app(self):
        plan = ASSEMBLER.image_plan(SOURCE.parents[2])
        apps = {app['app']: app for app in ASSEMBLER.tilolang_apps(plan)}
        self.assertIn('tl-notes', apps)
        self.assertEqual(apps['tl-notes']['dir'], 'apps/tl/notes')
        self.assertEqual(apps['tl-notes']['id'], 'so.tilo.notes')

    def test_a_package_outside_apps_tl_or_naming_no_runtime_is_refused(self):
        for entry in (
            {'app': 'tl-notes', 'dir': '../notes', 'id': 'so.tilo.notes',
             'runtime': 'tilolang/0.1.0+tilolang'},
            {'app': 'tl-notes', 'dir': 'apps/tl/notes', 'id': '',
             'runtime': 'tilolang/0.1.0+tilolang'},
            {'app': 'tl-notes', 'dir': 'apps/tl/notes', 'id': 'so.tilo.notes',
             'runtime': 'tilo-runtime/2026.07'},
            {'app': 'notes', 'dir': 'apps/tl/notes', 'id': 'so.tilo.notes',
             'runtime': 'tilolang/0.1.0+tilolang'},
        ):
            with self.subTest(entry=entry):
                with self.assertRaises(ValueError):
                    ASSEMBLER.tilolang_apps({'tilolang': [entry]})

    def test_the_packer_is_told_the_plan_and_the_tilolang_compiler(self):
        with tempfile.TemporaryDirectory(prefix='tilolang-pack-') as directory:
            stage = Path(directory)
            (stage / 'work').mkdir()
            (stage / 'work/runtime-version').write_text('2026.07+native.' + 'a' * 32)
            plan_path = stage / 'work/app-plan.json'
            plan_path.write_text(json.dumps(self.PLAN))
            args = SimpleNamespace(
                repo=native_graph(directory), target_dir=stage, stage=stage,
                profile='thin-app', features='', app=None, cohort='discord',
                plan=self.PLAN, app_plan=plan_path)
            with patch.object(ASSEMBLER, 'run') as run:
                ASSEMBLER.package_inside(args)
            environment = run.call_args.kwargs['env']
            self.assertEqual(environment['APP_PLAN'], str(plan_path))
            self.assertEqual(environment['TILOLANG_BIN'], str(stage / 'release/tilolang'))
            self.assertEqual(environment['COHORT_APPS'], 'discord tl-discussion tl-notes')
            self.assertEqual(environment['REQUIRE_MIN'], '3')

    def test_the_tilolang_tool_is_built_only_for_tilolang_packages(self):
        # The runtime's one binary is a thin app the cohort's graph builds; the
        # tools build only `tilolang build`.
        with patch.object(ASSEMBLER, 'run') as run:
            ASSEMBLER.prepare_tools()
        self.assertNotIn('tilolang-cli', run.call_args.args[0])
        with patch.object(ASSEMBLER, 'run') as run:
            ASSEMBLER.prepare_tools(tilolang=True)
        argv = run.call_args.args[0]
        self.assertIn('tilolang-cli', argv)
        self.assertNotIn('tilolang-process', argv)

    def test_the_runtime_is_baked_by_the_shared_script_beside_the_toolkit(self):
        with patch.object(ASSEMBLER, 'run',
                          return_value=SimpleNamespace(stdout='0.1.0+tilolang\n')) as run:
            version = ASSEMBLER.bake_tilolang_runtime(
                Path('/repo'), Path('/target'), 'thin-app',
                Path('/identity.json'), Path('/usr/lib/tilo-runtime'))
        self.assertEqual(version, '0.1.0+tilolang')
        argv = run.call_args.args[0]
        self.assertEqual(argv[:2], ['bash', '-c'])
        self.assertIn('. /repo/tools/apps/tilolang_packages.sh', argv[2])
        self.assertIn('tilolang_bake_runtime', argv[2])
        self.assertIn('"$1/$version" "$version"', argv[2])
        self.assertEqual(argv[3:], ['bake-tilolang-runtime', '/usr/lib/tilo-runtime'])
        self.assertIn('/target/thin-app/tilolang-process', argv[2])
        self.assertNotIn('/target/release/tilolang-process', argv[2])


class RuntimeFonts(unittest.TestCase):
    """The packaging namespaces have no network and an empty /tmp: the fonts are fetched before
    them, into a cache they can read."""

    def fetch(self, environ):
        calls = []
        with patch.dict(os.environ, environ, clear=True), \
                patch.object(ASSEMBLER, 'run', lambda argv, **_: calls.append(argv)):
            ASSEMBLER.fetch_runtime_fonts(Path('/src'), Path('/target'))
            return calls, os.environ.get('TILO_FONT_ASSET_CACHE')

    def test_without_a_cache_the_build_directory_holds_the_fetched_fonts(self):
        calls, cache = self.fetch({'HOME': '/tmp'})
        self.assertEqual(cache, '/target/font-artifacts')
        self.assertEqual(calls, [['python3', '/src/tools/font-catalog.py', 'root',
                                  '/src/crates/ui/ui-core/assets/fonts', '--scope', 'product']])

    def test_a_cache_the_caller_names_is_kept(self):
        self.assertEqual(self.fetch({'TILO_FONT_ASSET_CACHE': '/cache'})[1], '/cache')
        calls, cache = self.fetch({'TILO_TEST_CACHE_DIR': '/tests'})
        self.assertIsNone(cache)
        self.assertEqual(len(calls), 1)

    def test_a_supplied_catalog_needs_no_fetch(self):
        self.assertEqual(self.fetch({'TILO_FONT_CATALOG_ROOT': '/fonts'}), ([], None))

if __name__ == '__main__':
    unittest.main()
