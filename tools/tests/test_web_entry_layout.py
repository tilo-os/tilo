"""The web entry's layout: the pages, the versioned directory, and the module hints.

layout.py runs in the web entry's build context (tools/ci/publish/web-entry-context.sh): it
moves a desktop bundle under `v/<hash>/` and writes the two entry pages. What a first visit
downloads depends on what it writes, so these run the production script over a bundle made of
the real entry pages and a module graph like the bundle's (three and four levels deep), and
then over the runtime's own modules, to check the graph the shipped entry module gets.
"""
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
CONTAINER = ROOT / 'crates/core/tilo-browser-runtime/container'
WEB = ROOT / 'crates/core/tilo-browser-runtime/web'
LAYOUT = CONTAINER / 'layout.py'

# The parts of layout.py a test reads the module graph with, as it runs them there: the
# script lays its bundle out as it is imported, so its graph code is taken by the name the
# module gives it.
SOURCE = LAYOUT.read_text()


def graph_functions():
    """layout.py's regexes and graph functions, without laying anything out."""
    start = SOURCE.index('STRING = ')
    end = SOURCE.index('\nbundle, site = ')
    namespace = {'re': re, 'os': __import__('os'), 'pathlib': pathlib}
    exec(compile(textwrap.dedent(SOURCE[start:end]), str(LAYOUT), 'exec'), namespace)
    return namespace


class AppBundles(unittest.TestCase):
    def test_dependency_files_are_stable_across_hash_seeds(self):
        # Run the page builder's Python collector without building WASM or fetching fonts.
        page = ROOT / 'crates/lang/tilolang-web/build-page.sh'
        collector = page.read_text().split("""python3 - "$out" <<'PY'\n""", 1)[1].split('\nPY\n', 1)[0]
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            sources = {}
            for name, imports in {
                'desk': ['notes', 'tasks', 'notes'],
                'notes': ['common'],
                'tasks': ['common'],
                'common': [],
                'unrelated': [],
            }.items():
                path = root / 'apps/tl' / name / 'app.tl'
                path.parent.mkdir(parents=True)
                source = f'app so.tilo.{name} "{name}"\n' + ''.join(
                    f'use so.tilo.{dep}\n' for dep in imports)
                path.write_text(source)
                sources[name] = (path.relative_to(root).as_posix(), source)

            def collect(seed):
                out = root / seed
                (out / 'apps').mkdir(parents=True)
                subprocess.run([sys.executable, '-', str(out)], input=collector, text=True,
                               cwd=root, env=dict(os.environ, PYTHONHASHSEED=seed), check=True)
                return (out / 'apps/desk.json').read_bytes()

            first = collect('1')
            self.assertEqual(first, collect('2'))
            self.assertEqual(json.loads(first, object_pairs_hook=list),
                             [sources[name] for name in ('desk', 'notes', 'common', 'tasks')])


class Layout(unittest.TestCase):
    def bundle(self, root):
        """A bundle: the real entry pages, and a module graph as deep as the shipped one."""
        bundle = root / 'bundle'
        (bundle / 'pkg').mkdir(parents=True)
        for page in ('index.html', 'app/index.html', 'sign-in.html'):
            (bundle / page).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(WEB / page, bundle / page)
        # The sign-in page's own module, and the modules it imports: a page
        # whose graph is four modules, not the desktop's.
        shutil.copy(WEB / 'sign-in.mjs', bundle / 'sign-in.mjs')
        # entry-page.mjs imports four modules (the three the page hints itself
        # among them), two of those two more, and one of those a fourth; the rest
        # is what a module may mention without importing.
        modules = {
            'public-entry.mjs': "import './wait-list.mjs';\n"
                                "const desktop = () => import('./entry-page.mjs');\n",
            'wait-list.mjs': "export const form = 1;\n",
            'entry-page.mjs': "import {a} from './host.mjs';\n"
                              "export * from './arrival.mjs';\n"
                              "const lazy = () => import('./never-preloaded.mjs');\n"
                              "import {boot} from './entry.mjs';\n"
                              "import {connectPeer} from './peer.mjs';\n",
            'entry.mjs': "export const boot = 1;\n",
            'peer.mjs': "export const connectPeer = 1;\n",
            'arrival.mjs': "import './desktop.mjs';\n",
            'host.mjs': "import {b} from './session/peer.mjs';\nimport './session/live.mjs';\n"
                        "import {\n  c,\n  d,\n} from './table.mjs';\n",
            'table.mjs': "export const table = 1;\n",
            'session/peer.mjs': "export {c} from './live.mjs';\nimport './buffers.mjs';\n",
            # A comment and a string import nothing; the inline module may.
            'session/live.mjs': "// import './in-a-comment.mjs'\n"
                                "const s = \"import './in-a-string.mjs'\";\n"
                                "import 'data:text/javascript,export default 1';\n",
            'session/buffers.mjs': "export const buffers = 1;\n",
            'desktop.mjs': "export const desktop = 1;\n",
            'never-preloaded.mjs': "export const never = 1;\n",
            'in-a-comment.mjs': "export const no = 1;\n",
            'in-a-string.mjs': "export const no = 1;\n",
            'identity.mjs': "export const keptIdentity = () => null;\n",
            'device-key.mjs': "export const openDeviceKey = () => null;\n",
            'identity-profile.mjs': "export const identityProfile = () => '';\n",
            'entered-workspaces.mjs': "export const enteredWorkspaces = () => [];\n",
            # The first screen's module, which the entry page loads by a script
            # of its own as well as through the entry module.
            'first-screen.mjs': "export const firstScreen = null;\n",
        }
        for name, text in modules.items():
            module = bundle / name
            module.parent.mkdir(parents=True, exist_ok=True)
            module.write_text(text)
        (bundle / 'pkg/tilo_browser_runtime_bg.wasm').write_bytes(b'\0asm')
        (bundle / 'apple-touch-icon.png').write_bytes(b'\x89PNG')
        (bundle / 'manifest.json').write_text('{"start_url": "./"}')
        (bundle / 'icon.svg').write_text('<svg/>')
        (bundle / 'TiloSans.ttf').write_bytes(b'\0\1\0\0')
        files = {}
        for path in sorted(bundle.rglob('*')):
            if path.is_file():
                files[path.relative_to(bundle).as_posix()] = hashlib.sha256(path.read_bytes()).hexdigest()
        (bundle / 'build.json').write_text(json.dumps({'files': files, 'revision': 'a' * 40}))
        return bundle

    def lay_out(self, root):
        bundle = self.bundle(root)
        site = root / 'site'
        result = subprocess.run([sys.executable, '-I', str(LAYOUT), str(bundle), str(site)],
                                capture_output=True, text=True)
        return result, site

    def page(self, site, name):
        return (site / name).read_text()

    # The sign-in page's module and what it statically imports, in the order a
    # browser meets them.
    SIGN_IN = ('sign-in.mjs', 'device-key.mjs', 'entered-workspaces.mjs', 'identity.mjs', 'identity-profile.mjs')

    def hints(self, site, page):
        # A hint may say how soon it is wanted (`fetchpriority`) beside where.
        return re.findall(r'<link\b[^>]*\brel="modulepreload"[^>]*\bhref="([^"]+)"[^>]*>',
                          self.page(site, page))

    # The entry module's whole static graph, in the order a browser meets it: the
    # page's own modulepreload of the entry module, then the modules it imports,
    # each level in import order. Dynamic imports, comments and strings name no
    # module.
    PUBLIC = ('public-entry.mjs', 'wait-list.mjs')
    EXPECTED = ('entry-page.mjs', 'host.mjs', 'arrival.mjs', 'entry.mjs', 'peer.mjs',
                'session/peer.mjs', 'session/live.mjs', 'table.mjs', 'desktop.mjs',
                'session/buffers.mjs')

    def test_every_module_the_entry_module_reaches_is_a_hint(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            version = result.stdout.strip()
            self.assertEqual(self.hints(site, 'index.html'),
                             [f'./v/{version}/{name}' for name in self.PUBLIC])

    def test_every_script_a_page_loads_is_a_file_of_the_site(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            version = result.stdout.strip()
            for page in ('index.html', 'app/index.html', 'sign-in.html'):
                for src in re.findall(r'<script\b[^>]*\bsrc="([^"]+)"', self.page(site, page)):
                    self.assertIn(f'v/{version}/', src, f'{page} loads {src} outside the versioned directory')
                    self.assertTrue((site / page).parent.joinpath(src).resolve().is_file(), f'{page}: {src}')
            self.assertIn(f'src="./v/{version}/first-screen.mjs"', self.page(site, 'index.html'))

    def test_the_app_entry_page_points_one_level_up(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            version = result.stdout.strip()
            hints = self.hints(site, 'app/index.html')
            self.assertEqual(hints, [f'../v/{version}/{name}' for name in self.EXPECTED])
            for href in re.findall(r'href="([^"]+)"', self.page(site, 'app/index.html')):
                if href.startswith('data:'):
                    continue
                self.assertTrue((site / 'app' / href).is_file(), href)

    def test_the_wasm_preload_follows_into_the_versioned_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            version = result.stdout.strip()
            for page, prefix in (('index.html', './'), ('app/index.html', '../')):
                preloads = re.findall(r'<link rel="preload" href="([^"]+)"', self.page(site, page))
                self.assertEqual(preloads, [f'{prefix}v/{version}/pkg/tilo_browser_runtime_bg.wasm'])

    def test_a_dynamic_import_is_not_preloaded(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn('entry-page.mjs', ''.join(self.hints(site, 'index.html')))
            hints = ''.join(self.hints(site, 'app/index.html'))
            self.assertNotIn('never-preloaded', hints)
            self.assertNotIn('in-a-comment', hints)
            self.assertNotIn('in-a-string', hints)

    def test_the_hints_follow_the_ones_the_page_was_written_with(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            text = self.page(site, 'index.html')
            wasm = text.index('rel="preload"')
            for hint in self.hints(site, 'index.html'):
                self.assertLess(wasm, text.index(hint))
            self.assertEqual(len(set(self.hints(site, 'index.html'))), len(self.PUBLIC))

    def test_the_sign_in_page_starts_its_own_module_and_loads_no_desktop(self):
        with tempfile.TemporaryDirectory() as directory:
            result, site = self.lay_out(pathlib.Path(directory))
            self.assertEqual(result.returncode, 0, result.stderr)
            version = result.stdout.strip()
            self.assertEqual(self.hints(site, 'sign-in.html'),
                             [f'./v/{version}/{name}' for name in self.SIGN_IN])
            text = self.page(site, 'sign-in.html')
            self.assertIn(f"from './v/{version}/sign-in.mjs';", text)
            for href in re.findall(r'href="([^"]+)"', text):
                if href.startswith('data:'):
                    continue
                # A link to a directory (`./` is the site's own root) is laid out too.
                target = site / href
                self.assertTrue(target.is_file() or target.is_dir(), href)
            self.assertFalse((site / 'v' / version / 'sign-in.html').exists(),
                             'a page under v/ would be served with that directory\'s own entry.json')

    def test_a_bundle_without_a_sign_in_page_lays_out_without_one(self):
        # An app's own bundle serves no sign-in route: it carries no page.
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            bundle = self.bundle(root)
            (bundle / 'sign-in.html').unlink()
            result = subprocess.run([sys.executable, '-I', str(LAYOUT), str(bundle),
                                     str(root / 'site')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse((root / 'site' / 'sign-in.html').exists())
            self.assertTrue((root / 'site' / 'index.html').is_file())

    def test_the_layout_is_deterministic(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            first, site = self.lay_out(root / 'one')
            self.assertEqual(first.returncode, 0, first.stderr)
            one = {path.relative_to(site): path.read_bytes()
                   for path in sorted(site.rglob('*')) if path.is_file()}
            shutil.rmtree(root / 'one')
            second, site = self.lay_out(root / 'two')
            self.assertEqual(second.returncode, 0, second.stderr)
            other = {path.relative_to(site): path.read_bytes()
                     for path in sorted(site.rglob('*')) if path.is_file()}
            self.assertEqual(one, other, 'the same bundle lays out the same version, byte for byte')

    def test_a_module_the_entry_module_imports_but_the_bundle_lacks_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            bundle = self.bundle(root)
            (bundle / 'desktop.mjs').unlink()
            build = json.loads((bundle / 'build.json').read_text())
            del build['files']['desktop.mjs']
            (bundle / 'build.json').write_text(json.dumps(build))
            result = subprocess.run([sys.executable, '-I', str(LAYOUT), str(bundle),
                                     str(root / 'site')], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('desktop.mjs', result.stderr)

    def test_a_page_without_its_imports_is_refused(self):
        # A page that stops importing the entry module (or imports it twice)
        # would lay out to a page that loads nothing; layout.py says so.
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            for name, statement in (('index.html', ""),
                                    ('app/index.html', "from '../entry-page.mjs';\n"
                                                       "from '../entry-page.mjs';\n")):
                bundle = self.bundle(root / name.replace('/', '-'))
                page = bundle / name
                text = page.read_text()
                marker = "from './public-entry.mjs';" if name == 'index.html' else "from '../entry-page.mjs';"
                text = text.replace(marker, statement)
                page.write_text(text)
                result = subprocess.run([sys.executable, '-I', str(LAYOUT), str(bundle),
                                         str(root / f'site-{name.replace("/", "-")}')],
                                        capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0, name)
                self.assertIn('import', result.stderr, name)


class ShippedGraph(unittest.TestCase):
    """The graph layout.py reads out of the runtime's own modules."""

    @unittest.skipUnless((WEB / 'entry-page.mjs').is_file(), 'the runtime sources are not here')
    def test_the_shipped_entry_module_reaches_what_it_imports_however_deep(self):
        layout = graph_functions()
        graph = layout['graph'](WEB / 'entry-page.mjs')
        for module in graph:
            self.assertTrue(module.is_file(), module)
        names = {module.name for module in graph}
        self.assertIn('host.mjs', names)
        self.assertIn('entry-page.mjs', names)
        # Calls reach the page through peer.mjs, voice-peer.mjs and voice.mjs: the graph
        # follows every static import, not just the entry module's own.
        self.assertIn('voice-video.mjs', names)
        # A module a dynamic import names is preloaded only if a static import
        # reaches it too: the server a page connects to when it has one is not
        # preloaded.
        self.assertNotIn('server.mjs', names)

    @unittest.skipUnless((WEB / 'entry-page.mjs').is_file(), 'the runtime sources are not here')
    def test_every_hint_is_a_file_of_the_runtime(self):
        layout = graph_functions()
        for module in layout['graph'](WEB / 'entry-page.mjs'):
            self.assertTrue(module.resolve().is_relative_to(WEB.resolve()), module)
            self.assertEqual(module.suffix, '.mjs', module)


if __name__ == '__main__':
    unittest.main()
