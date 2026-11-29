"""Build the GStreamer a macOS tilolang runtime carries, from pinned source, once.

    gstreamer_runtime.py build OUT [--cache DIR]
    gstreamer_runtime.py plugins OUT      print the plugin modules the build installed

fetches the tarballs `tools/ci/media_included.toml` pins, builds them with Meson and the Mac's
command-line clang, and leaves `OUT` holding:

    OUT/prefix/                     the GStreamer install: headers and pkg-config files for a
                                    build of tilolang-process, the dylibs and plugin modules the
                                    runtime stages, `share/locale`, and every licence
    OUT/prefix/bin/pkgconf          the pkg-config Meson and cargo read the prefix with
    OUT/manifest.json               every installed file's SHA-256, every source tarball's, the
                                    plugin set the build was asked for

Nothing is taken from the host's package manager: no Homebrew bottle, no system library. The
GStreamer monorepo tarball pins each dependency it wraps by SHA-256; this project pins the rest,
and the ones GStreamer pins only by a git revision (ORC, libvpx) or does not carry (theora,
libass, vorbis without its encoder) are built here first from their own tarballs.

The plugin set is read from `tools/ci/media_included.toml`, the same manifest the runtime's
closure review reads on macOS and the OS image's element check reads on Linux, so a codec is
added to both platforms at once. The dependencies are the directories GStreamer's own subproject
wraps pin: GLib, the text stack (freetype, fontconfig, fribidi, harfbuzz, cairo, pango), the BSD
codec libraries (ogg, vorbis, theora, opus, FLAC, dav1d, libvpx), and ORC.

`build` is meant for the macOS build node: it takes the libvpx target and the OSX/CoreAudio
plugins from the host. Every source pin and plugin name is host-independent, so a Linux host
builds the same closure minus `osxaudio` and `applemedia`, which is how this recipe is checked
where no Mac is at hand.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import time
import tomllib
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
MANIFEST = ROOT / 'tools' / 'ci' / 'media_included.toml'
# The wheels Meson and Ninja come from. They are tools, not linked into anything, but nothing is
# left to the host's own package manager to have.
TOOLS = {
    'meson': (
        'https://files.pythonhosted.org/packages/57/99/36cd25f9598eef70db97577440a70a360af505f6f01c2338a18d1556079c/meson-1.12.1-py3-none-any.whl',
        '930bc7542cbd9f57009e182fd014eba48cf1a0180a7b9006d2d32d8f168d8b02',
    ),
    'ninja-macos-arm64': (
        'https://files.pythonhosted.org/packages/b5/b8/90a9518f2264637084d6199bc20c2f3fb97fefc4c474d277720150c3bd6d/ninja-1.13.2-py3-none-macosx_10_9_universal2.whl',
        'fd82e26c0706ad4ab88e5fdd26f3fab0a987a90f810160f6c322e752c6af298b',
    ),
    'ninja-linux-x86_64': (
        'https://files.pythonhosted.org/packages/6e/53/ebfed7b689c338dd8ebeec9c0730c8d56821292f14e2536e5f3ef1a05744/ninja-1.13.2-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl',
        '65a24341b5ac09fcadcc37082660be40a94174e51a937fabf6e2cae26225fa2c',
    ),
    'ninja-linux-aarch64': (
        'https://files.pythonhosted.org/packages/35/54/7368ce188625e39acc03ee362bb86cc9bfa6ad15e25c50889ae36e2889b3/ninja-1.13.2-py3-none-manylinux2014_aarch64.manylinux_2_17_aarch64.whl',
        'd775a5e43e9088f507a6250d57fcf5678eb31268c545feb5064ffeee33735622',
    ),
}
# The plugins the base, good, bad and ugly modules build in the first pass: everything the
# runtime ships except what depends on a library the first pass installs (PHASE_2).
PHASE_1 = {
    'gst-plugins-base': ['app', 'audioconvert', 'audioresample', 'gl', 'ogg', 'opus', 'pango',
                         'playback', 'subparse', 'theora', 'typefind', 'videoconvertscale',
                         'volume', 'vorbis'],
    'gst-plugins-good': ['apetag', 'audiofx', 'audioparsers', 'autodetect', 'deinterlace',
                         'flac', 'id3demux', 'isomp4', 'matroska', 'videofilter', 'vpx',
                         'wavparse'],
    'gst-plugins-bad': ['aiff', 'videoparsers'],
    'gst-plugins-ugly': ['asfdemux'],
}
# Enabled in the same build directory once the first pass installed the text stack: libass, which
# assrender links, needs freetype, fontconfig, harfbuzz and fribidi, which the pango plugin builds.
PHASE_2 = {
    'gst-plugins-bad': ['assrender'],
}
# The Mac's own decoders and audio output; absent elsewhere.
MACOS_PLUGINS = {'gst-plugins-bad': ['applemedia'], 'gst-plugins-good': ['osxaudio']}
# The Meson options whose plugin carries another name.
OPTION_PLUGINS = {'gst-plugins-base': {'typefind': 'typefindfunctions', 'gl': 'opengl'},
                  'gst-plugins-bad': {'videoparsers': 'videoparsersbad'},
                  'gst-plugins-ugly': {'asfdemux': 'asf'}}
# Wrap files deleted before Meson runs: their libraries are built here instead, so Meson's
# `forcefallback` finds them in the prefix rather than cloning GStreamer's git ports.
NO_FALLBACK = ('orc', 'vpx', 'ogg', 'vorbis')


class BuildError(Exception):
    pass


def say(message):
    print(f'gstreamer: {message}', flush=True)


def run(argv, cwd=None, env=None):
    started = time.monotonic()
    say('$ ' + ' '.join(map(str, argv)))
    result = subprocess.run([str(a) for a in argv], cwd=cwd, env=env)
    if result.returncode:
        raise BuildError(f'{" ".join(map(str, argv))}: exit {result.returncode}')
    say(f'  {time.monotonic() - started:.0f}s')


def digest(path):
    value = hashlib.sha256()
    with path.open('rb') as stream:
        while chunk := stream.read(1024**2):
            value.update(chunk)
    return value.hexdigest()


def fetch(url, expected, cache):
    target = cache / Path(url).name
    if target.is_file() and digest(target) == expected:
        return target
    target.parent.mkdir(parents=True, exist_ok=True)
    temporary = target.with_suffix(target.suffix + '.part')
    say(f'fetch {url}')
    subprocess.run(['curl', '-fsSL', '--retry', '3', '--max-time', '900', '-o', str(temporary),
                    url], check=True)
    if digest(temporary) != expected:
        raise BuildError(f'{url}: SHA-256 differs from the pin')
    temporary.rename(target)
    return target


def unpack(archive, into):
    """A wheel or archive extracted as it is: what it holds is what its maker laid out."""
    into.mkdir(parents=True, exist_ok=True)
    if archive.name.endswith(('.zip', '.whl')):
        with zipfile.ZipFile(archive) as zipped:
            zipped.extractall(into)
    elif archive.name.endswith(('.tar.gz', '.tar.xz', '.tar.bz2')):
        with tarfile.open(archive) as tar:
            tar.extractall(into, filter='data')
    else:
        raise BuildError(f'unknown archive: {archive.name}')


def extract(archive, into):
    into.mkdir(parents=True, exist_ok=True)
    if archive.name.endswith(('.tar.gz', '.tar.xz', '.tar.bz2')):
        with tarfile.open(archive) as tar:
            tar.extractall(into, filter='data')
    elif archive.name.endswith(('.zip', '.whl')):
        with zipfile.ZipFile(archive) as zipped:
            zipped.extractall(into)
    else:
        raise BuildError(f'unknown archive: {archive.name}')
    entries = [entry for entry in into.iterdir() if entry.is_dir()]
    if len(entries) != 1:
        raise BuildError(f'{archive.name} holds {len(entries)} top-level directories')
    return entries[0]


class Tools:
    """Meson and Ninja from their wheels, and the pkg-config the prefix is read with."""

    def __init__(self, prefix, work, cache):
        self.prefix = prefix
        python = work / 'python'
        ninja = work / 'ninja'
        for directory in (python, ninja, prefix / 'bin'):
            directory.mkdir(parents=True, exist_ok=True)
        url, expected = TOOLS['meson']
        self.meson_python = python
        unpack(fetch(url, expected, cache / 'tools'), python)
        key = ('ninja-macos-arm64' if sys.platform == 'darwin' else
               'ninja-linux-aarch64' if os.uname().machine == 'aarch64' else
               'ninja-linux-x86_64')
        url, expected = TOOLS[key]
        wheel = fetch(url, expected, cache / 'tools')
        with zipfile.ZipFile(wheel) as zipped:
            script = next((name for name in zipped.namelist()
                           if name.endswith('.data/scripts/ninja')), None)
            if script is None:
                raise BuildError('ninja wheel has no ninja program')
            zipped.extract(script, ninja)
        program = next(path for path in ninja.rglob('ninja') if path.is_file())
        program.chmod(0o755)
        self.ninja = program

    def environment(self, source=None):
        env = dict(os.environ)
        env['PATH'] = f'{self.prefix / "bin"}:{env.get("PATH", "")}'
        env['PYTHONPATH'] = str(self.meson_python)
        env['PYTHONHOME'] = ''
        env.pop('PYTHONHOME', None)
        env['PKG_CONFIG_PATH'] = f'{self.prefix / "lib" / "pkgconfig"}'
        env['PKG_CONFIG_LIBDIR'] = env['PKG_CONFIG_PATH']
        env['MACOSX_DEPLOYMENT_TARGET'] = '13.0'
        env['CFLAGS'] = f'{env.get("CFLAGS", "")} -O2'.strip()
        env['CXXFLAGS'] = f'{env.get("CXXFLAGS", "")} -O2'.strip()
        return env

    def meson(self, argv, cwd, env):
        run([sys.executable, '-m', 'mesonbuild.mesonmain', *argv], cwd=cwd, env=env)

    def install(self, cwd, env, jobs):
        run([self.ninja, '-j', jobs], cwd=cwd, env=env)
        run([self.ninja, 'install'], cwd=cwd, env=env)


def pkgconf(archive, prefix, work, env):
    source = extract(archive, work / 'src' / 'pkgconf')
    build = work / 'extra' / 'pkgconf'
    build.mkdir(parents=True, exist_ok=True)
    run([source / 'configure', f'--prefix={prefix}', '--disable-static'], cwd=build, env=env)
    run(['make'], cwd=build, env=env)
    run(['make', 'install'], cwd=build, env=env)


def autotools(archive, name, prefix, work, env, arguments, after=None, jobs=None, patch=None):
    source = extract(archive, work / 'src' / name)
    if patch:
        patch(source)
    build = work / 'extra' / name
    build.mkdir(parents=True, exist_ok=True)
    run([source / 'configure', f'--prefix={prefix}', '--disable-static', '--enable-shared',
         *arguments], cwd=build, env=env)
    run(['make', f'-j{jobs or min(os.cpu_count() or 4, 8)}'], cwd=build, env=env)
    run(['make', 'install'], cwd=build, env=env)
    if after:
        after()


def tool(archive, name, prefix, work, env, arguments, jobs=None):
    """A build tool installed beside the prefix's libraries: flex and bison generate GStreamer's
    pipeline parser, which the runtime's programs use."""
    autotools(archive, name, prefix, work, env, arguments, jobs=jobs)


def meson_project(archive, name, prefix, work, tools, env, arguments):
    source = extract(archive, work / 'src' / name)
    build = work / 'extra' / name
    build.mkdir(parents=True, exist_ok=True)
    tools.meson(['setup', '--prefix', prefix, '--libdir', 'lib', '--buildtype', 'release',
                 '--default-library', 'shared', *arguments, source], cwd=build, env=env)
    tools.install(build, env, str(min(os.cpu_count() or 4, 8)))


def libvpx(archive, prefix, work, env):
    source = extract(archive, work / 'src' / 'libvpx')
    build = work / 'extra' / 'libvpx'
    build.mkdir(parents=True, exist_ok=True)
    machine = os.uname().machine
    if sys.platform == 'darwin':
        target = 'arm64-darwin20-gcc' if machine == 'arm64' else 'x86_64-darwin20-gcc'
    else:
        # The host port, without the assembler libvpx's x86 asm needs; the Mac build uses clang.
        target = 'generic-gnu'
    arguments = ['--disable-examples', '--disable-tools', '--disable-docs',
                 '--disable-unit-tests', '--enable-vp8', '--enable-vp9', '--enable-pic',
                 '--disable-webm-io', '--disable-libyuv']
    arguments += ['--enable-shared', '--disable-static']
    run([source / 'configure', f'--prefix={prefix}', f'--target={target}', *arguments],
        cwd=build, env=env)
    jobs = str(min(os.cpu_count() or 4, 8))
    run(['make', f'-j{jobs}'], cwd=build, env=env)
    run(['make', 'install'], cwd=build, env=env)


def vorbis(archive, prefix, work, env):
    def without_encoder():
        for pattern in ('libvorbisenc*', 'vorbisenc.pc'):
            for directory in (prefix / 'lib', prefix / 'lib' / 'pkgconfig'):
                for found in directory.glob(pattern):
                    found.unlink()

    def modern_linker(source):
        # libvorbis 1.3.7's configure puts the linker flag `-force_cpusubtype_ALL` in CFLAGS on
        # every Darwin, which Apple's current ld refuses; the tarball is pinned, so the edit is
        # part of the input.
        configure = source / 'configure'
        configure.write_text(configure.read_text().replace(' -force_cpusubtype_ALL', ''))
    autotools(archive, 'libvorbis', prefix, work, env, [f'--with-ogg={prefix}'],
              after=without_encoder, patch=modern_linker)


def theora(archive, prefix, work, env):
    # libtheora 1.1.1's `--disable-encode` still links a stub encoder library and fails, so the
    # build is the normal one and the encoder library is removed before GStreamer looks for it:
    # the plugin links the decoder alone.
    def without_encoder():
        for pattern in ('libtheoraenc*', 'libtheora.*', 'theora.pc', 'theoraenc.pc'):
            for directory in (prefix / 'lib', prefix / 'lib' / 'pkgconfig'):
                for found in directory.glob(pattern):
                    found.unlink()
    def decoder_only(source):
        # libtheora 1.1.1's encoder library calls the decoder's comment API without compiling it,
        # which the Mac's ld refuses, and the runtime ships no encoder: build and install the
        # decoder library alone.
        lib = source / 'lib' / 'Makefile.in'
        text = lib.read_text()
        old = 'lib_LTLIBRARIES = libtheoradec.la libtheoraenc.la libtheora.la'
        assert old in text
        lib.write_text(text.replace(old, 'lib_LTLIBRARIES = libtheoradec.la'))
        top = source / 'Makefile.in'
        text = top.read_text()
        old = 'SUBDIRS = lib include doc tests m4 $(EXAMPLES_DIR)'
        assert old in text
        top.write_text(text.replace(old, 'SUBDIRS = lib include m4'))
    autotools(archive, 'libtheora', prefix, work, env,
              ['--disable-examples', '--disable-vorbistest', '--disable-spec', '--disable-oggtest',
               f'--with-ogg={prefix}'], after=without_encoder, jobs='1', patch=decoder_only)


def libass(archive, prefix, work, env):
    autotools(archive, 'libass', prefix, work, env,
              ['--disable-libunibreak', f'--with-fribidi={prefix}', f'--with-freetype={prefix}',
               f'--with-fontconfig={prefix}', f'--with-harfbuzz={prefix}'])


def relocate_pkgconfig(prefix):
    """Every `.pc` describes the prefix relative to itself: a build given the install at another
    path finds its headers and libraries where they are."""
    for pc in (prefix / 'lib' / 'pkgconfig').glob('*.pc'):
        text = pc.read_text()
        text = text.replace(f'prefix={prefix}', 'prefix=${pcfiledir}/../..')
        text = text.replace(str(prefix), '${pcfiledir}/../..')
        pc.write_text(text)


def relocatable(prefix):
    """Every image in the install names its siblings relative to itself and its own id through
    `@rpath`, so the prefix finds its libraries wherever it is put: a build job's install is read
    by another job, and nothing keeps the path it was built at."""
    if sys.platform != 'darwin':
        return
    for path in sorted(list(prefix.rglob('*.dylib')) + [prefix / 'libexec' / 'gstreamer-1.0' / 'gst-plugin-scanner']):
        if not path.is_file():
            continue
        listed = subprocess.run(['/usr/bin/otool', '-L', str(path)], capture_output=True, text=True, check=True)
        lines = [line.strip().split(' (')[0] for line in listed.stdout.splitlines() if line.startswith('\t')]
        if not lines:
            continue
        command = ['/usr/bin/install_name_tool']
        if path.suffix == '.dylib':
            command += ['-id', f'@rpath/{path.name}']
        for dependency in lines[1:]:
            if dependency.startswith(str(prefix) + '/'):
                relative = os.path.relpath(dependency, path.parent)
                command += ['-change', dependency, f'@loader_path/{relative}']
            elif '/' not in dependency and (prefix / 'lib' / dependency).is_file():
                # libvpx installs its library under its bare name, so the plugin records that;
                # name it beside the loader as every other one is.
                relative = os.path.relpath(prefix / 'lib' / dependency, path.parent)
                command += ['-change', dependency, f'@loader_path/{relative}']
        if len(command) > 1:
            run(command + [str(path)])


def install_licences(prefix, work):
    """Each package's licence text, under `share/licenses/<package>/`, so the runtime carries the
    notices of everything it links: Meson installs none of them."""
    for parent in sorted({path.parent for path in work.rglob('*')
                          if path.is_file() and path.name.lower().startswith(
                              ('copying', 'licence', 'license', 'copyright'))}):
        name = parent.name
        if name in {'build', 'src', 'extra', 'target', 'tools', 'python', 'ninja'}:
            continue
        for path in sorted(parent.iterdir()):
            if not path.is_file() or path.is_symlink():
                continue
            if not path.name.lower().startswith(('copying', 'licence', 'license', 'copyright')):
                continue
            target = prefix / 'share' / 'licenses' / name / path.name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)


def plugins_rs(archive, prefix, work, env):
    """The two Rust plugins the runtime ships, built against the prefix it just installed. The
    archive is GStreamer's development tree: its dependencies are git revisions there, and two
    members want libraries outside crates.io. The release's lock, in this repository, pins every
    registry crate, and those two members are left out of it."""
    source = extract(archive, work / 'src' / 'gst-plugins-rs')
    run([sys.executable, source / 'replace_git_deps.py', source])
    manifest = source / 'Cargo.toml'
    text = manifest.read_text()
    for member in ('    "video/ffv1",\n', '    "mux/flavors",\n'):
        if member not in text:
            raise BuildError('gst-plugins-rs workspace changed: ' + member.strip())
        text = text.replace(member, '')
    manifest.write_text(text)
    shutil.copyfile(HERE / 'gst-plugins-rs.lock', source / 'Cargo.lock')
    build = work / 'extra' / 'gst-plugins-rs'
    build.mkdir(parents=True, exist_ok=True)
    env = dict(env, CARGO_TARGET_DIR=str(build / 'target'))
    run(['cargo', 'build', '--release', '--locked', '-p', 'gst-plugin-dav1d',
         '-p', 'gst-plugin-reqwest', '--no-default-features',
         '--features', 'gst-plugin-reqwest/rustls-ring'], cwd=source, env=env)
    built = build / 'target' / 'release'
    suffix = '.dylib' if sys.platform == 'darwin' else '.so'
    for name in ('gstdav1d', 'gstreqwest'):
        run(['install', '-m', '0755', built / f'lib{name}{suffix}',
             prefix / 'lib' / 'gstreamer-1.0' / f'lib{name}{suffix}'])


def plugin_options(manifest, monorepo, macos, phase):
    wanted = set(manifest['plugins']['player'] + manifest['plugins']['decoders'] +
                 manifest['plugins']['render'] + manifest['plugins']['music'])
    mac_plugins = {name for names in MACOS_PLUGINS.values() for name in names}
    wanted = wanted | mac_plugins if macos else wanted - mac_plugins
    modules = {
        'gst-plugins-base': PHASE_1['gst-plugins-base'] + PHASE_2.get('gst-plugins-base', []),
        'gst-plugins-good': PHASE_1['gst-plugins-good'],
        'gst-plugins-bad': PHASE_1['gst-plugins-bad'] + PHASE_2.get('gst-plugins-bad', []),
        'gst-plugins-ugly': PHASE_1['gst-plugins-ugly'],
    }
    options = []
    for module in modules:
        for line in (monorepo / 'subprojects' / module / 'meson.options').read_text().splitlines():
            stripped = line.strip()
            if not stripped.startswith("option('") or not re.search(r"type\s*:\s*'feature'", stripped):
                # Only feature options switch a plugin on or off; a combo or string option set to
                # `disabled` is refused by Meson.
                continue
            name = stripped.removeprefix("option('").split("'", 1)[0]
            if name in ('orc', 'orc-compiler'):
                # ORC is a library the modules use, not a plugin, and it is enabled below.
                continue
            plugin = OPTION_PLUGINS.get(module, {}).get(name, name)
            if plugin not in wanted:
                options.append(f'-D{module}:{name}=disabled')
                continue
            if name in PHASE_1.get(module, []):
                options.append(f'-D{module}:{name}=enabled')
    # ORC is a build option, not a plugin: the modules use it for SIMD and the runtime links it.
    for module in ('gst-plugins-base', 'gst-plugins-good', 'gst-plugins-bad'):
        options.append(f'-D{module}:orc=enabled')
    if macos:
        for module, names in MACOS_PLUGINS.items():
            for name in names:
                options.append(f'-D{module}:{name}=enabled')
    if phase == 2:
        for module, names in PHASE_2.items():
            for name in names:
                options.append(f'-D{module}:{name}=enabled')
    return options


def build(manifest, out, work, cache):
    prefix = out / 'prefix'
    for directory in (work, prefix):
        if directory.exists():
            shutil.rmtree(directory)
        directory.mkdir(parents=True)
    pinned = {entry['name']: entry for entry in manifest['sources']}
    archives = {name: fetch(entry['url'], entry['sha256'], cache) for name, entry in pinned.items()}
    tools = Tools(prefix, work, cache)
    env = tools.environment()
    jobs = str(min(os.cpu_count() or 4, 8))
    pkgconf(archives['pkgconf'], prefix, work, env)
    # GStreamer generates its pipeline parser with flex and bison at configure time. The Mac takes
    # bison from the pinned prebuilt binary GStreamer's own build fetches. Flex's own bootstrap
    # links a scanner it is still generating, so it builds one job at a time.
    tool(archives['flex'], 'flex', prefix, work, env, ['--disable-bootstrap', '--disable-libfl'], jobs='1')
    # Fontconfig asks gperf at configure time what its generated tables look like. GStreamer's
    # build has a gperf subproject that Meson then refuses to run during configuration, so the
    # program is built here and found on PATH.
    tool(archives['gperf'], 'gperf', prefix, work, env, [])

    # The tarballs GStreamer pins only by a git revision, the plugins it does not carry, and
    # vorbis without its encoder, built into the prefix first.
    # orcc, which generates GStreamer's SIMD code during the build, runs with the prefix's liborc
    # by an rpath: a library search path for the whole build would also hand the host's python
    # this prefix's expat, which its own pyexpat does not match.
    meson_project(archives['orc'], 'orc', prefix, work, tools, env,
                  ['--wrap-mode=nodownload',
                   f'-Dc_link_args=-Wl\\,-rpath\\,{prefix / "lib"}'])
    libvpx(archives['libvpx'], prefix, work, env)
    # GStreamer's C modules never ask for dav1d: its decoder is the Rust plugin, whose
    # `dav1d-sys` needs the C library on the system. Build it here, before that crate.
    meson_project(archives['dav1d'], 'dav1d', prefix, work, tools, env,
                  ['--wrap-mode=nodownload', '-Denable_tools=false', '-Denable_examples=false',
                   '-Denable_tests=false', '-Denable_docs=false'])
    autotools(archives['libogg'], 'libogg', prefix, work, env, [])
    vorbis(archives['libvorbis'], prefix, work, env)
    theora(archives['libtheora'], prefix, work, env)

    monorepo = extract(archives['gstreamer'], work / 'src' / 'gstreamer')
    patch_player_plugins(monorepo)
    patch_applemedia_gl(monorepo)
    patch_release_date(monorepo)
    # Each module's docs are always entered, and with the docs off they still ask the gstreamer
    # subproject for a generator it defines only when its own docs build. Skip them first.
    for module in ('gst-plugins-base', 'gst-plugins-good', 'gst-plugins-bad', 'gst-plugins-ugly'):
        path = monorepo / 'subprojects' / module / 'docs' / 'meson.build'
        text = path.read_text()
        guard = "if not get_option('doc').enabled()\n  subdir_done()\nendif\n\n"
        if not text.startswith(guard):
            path.write_text(guard + text)
    for name in NO_FALLBACK:
        for found in (monorepo / 'subprojects').glob(f'{name}.wrap'):
            found.unlink()
    macos = sys.platform == 'darwin'
    common = [
        # Every plugin option is named below, on or off, so no plugin comes in by itself. Auto
        # features off keeps a fallback project's tests, docs and optional helpers out; the few
        # the runtime needs are enabled by name (pango's backends, ORC).
        '-Dauto_features=disabled', '-Dbase=enabled', '-Dgood=enabled', '-Dbad=enabled',
        '-Dugly=enabled', '-Dlibav=disabled', '-Ddevtools=disabled', '-Dges=disabled',
        '-Drtsp_server=disabled', '-Drs=disabled', '-Dpython=disabled', '-Dsharp=disabled',
        '-Dtls=disabled', '-Dlibnice=disabled', '-Dgtk=disabled', '-Dgst-full=disabled',
        '-Dgst-examples=disabled',
        '-Dgstreamer:coretracers=disabled', '-Dgstreamer:ptp-helper=disabled',
        # Pango's text backends and font discovery are what the pango plugin and libass need.
        '-Dpango:fontconfig=enabled', '-Dpango:cairo=enabled', '-Dpango:freetype=enabled',
        # The fallback projects build their tests and docs when they find the tools; the runtime
        # needs neither, and glib's tests alone are minutes of compile.
        '-Dglib:tests=false', '-Dglib:documentation=false', '-Dglib:introspection=disabled',
        '-Dglib:man-pages=disabled', '-Dglib:dtrace=disabled',
        '-Dpango:build-testsuite=false', '-Dpango:build-examples=false',
        '-Dpango:documentation=false', '-Dpango:man-pages=false',
        '-Dpango:introspection=disabled',
        '-Dfontconfig:tests=disabled', '-Dfontconfig:tools=disabled', '-Dfontconfig:doc=disabled',
        '-Dharfbuzz:tests=disabled', '-Dharfbuzz:docs=disabled',
        '-Dcairo:tests=disabled', '-Dfreetype2:tests=disabled',
        # Pangocairo draws through Cairo's PNG and compressed surfaces, which Cairo's sources
        # assume whenever its SVG surface is built.
        '-Dcairo:png=enabled', '-Dcairo:zlib=enabled', '-Dcairo:freetype=enabled',
        '-Dcairo:fontconfig=enabled',
        '-Dorc-source=system', '-Dpackage-name=Tilo',
        '-Dpackage-origin=https://code.tilo.so/tilo/tilo',
        '-Dtests=disabled', '-Dexamples=disabled', '-Dintrospection=disabled',
        '-Ddoc=disabled', '-Dgtk_doc=disabled', '-Dnls=disabled', '-Dtools=disabled',
        '-Dbenchmarks=disabled',
        # The parser is generated by flex and bison; the Mac has both (bison from GStreamer's own
        # pinned binary), and a Linux host checking this recipe leaves it out.
        *([] if sys.platform == 'darwin' else ['-Dgstreamer:gst_parse=false']),
        # A dependency the prefix does not hold comes from the wrap file whose SHA-256 pins it.
        # `forcefallback` would also force a wrap for a program, and fontconfig's own gperf
        # subproject cannot be run while the build is configuring; the prefix's pkg-config is the
        # only one this build reads, so the host's libraries are reached by neither.
        '--wrap-mode=default',
        # Meson also finds a library by CMake files, which name no pkg-config directory: the host
        # image's harfbuzz 14 answered pango that way. These are the libraries the prefix does
        # not hold, and each comes from the wrap file that pins it by SHA-256.
        '--force-fallback-for=' + ','.join([
            'glib-2.0', 'gobject-2.0', 'gio-2.0', 'gio-unix-2.0', 'gmodule-2.0',
            'gmodule-no-export-2.0', 'pcre2', 'libffi', 'intl', 'zlib', 'libpng', 'pixman-1',
            'cairo', 'expat', 'fontconfig', 'freetype2', 'fribidi', 'harfbuzz', 'pango',
            'opus', 'flac']),
    ]
    builddir = work / 'monorepo'
    builddir.mkdir()
    tools.meson(['setup', '--prefix', prefix, '--libdir', 'lib', '--buildtype=release',
                 '--default-library=shared', *common,
                 *plugin_options(manifest, monorepo, macos, 1), monorepo],
                cwd=builddir, env=env)
    executable_scripts(monorepo / 'subprojects')
    executable_scripts(builddir)
    tools.install(builddir, env, jobs)
    relocate_pkgconfig(prefix)

    libass(archives['libass'], prefix, work, env)
    # Reconfigure the same build directory: the plugins that needed the text stack, libtheora,
    # libvorbis and libass are enabled now, and only they build.
    tools.meson(['configure', builddir, *plugin_options(manifest, monorepo, macos, 2)],
                cwd=builddir, env=env)
    tools.install(builddir, env, jobs)
    plugins_rs(archives['gst-plugins-rs'], prefix, work, env)
    relocatable(prefix)
    install_licences(prefix, work)
    relocate_pkgconfig(prefix)

    write_manifest(out, prefix, manifest, archives)
    check_plugins(prefix, manifest, macos)
    return prefix




def patch_release_date(monorepo):
    """GStreamer's configured release date comes from a script that fails when it cannot find the
    exact version, which a reconfigure can hit; the newest release in the pinned file is the
    same date and never fails."""
    for script in monorepo.rglob('extract-release-date-from-doap-file.py'):
        text = script.read_text()
        old = "sys.exit('Could not find a release with version {} in {}'.format(release_version, doap_fn))"
        if old not in text:
            continue
        text = text.replace(old, "dates = [v.findtext('doap:created', namespaces=namespaces)\n"
                                 "         for v in root.findall('doap:release/doap:Version', namespaces=namespaces)]\n"
                                 "print(max(date for date in dates if date))")
        script.write_text(text)


def patch_applemedia_gl(monorepo):
    """applemedia compiles and links the GL library even when the GL plugins are off, but
    GStreamer makes that dependency optional with them: a player with applemedia and no GL
    plugins then links nothing that exports the GL symbols."""
    meson = monorepo / 'subprojects' / 'gst-plugins-bad' / 'meson.build'
    text = meson.read_text()
    for name in ('gstgl_dep', 'gstglproto_dep'):
        old = (f"{name} = dependency("
               f"'gstreamer-gl{'' if name == 'gstgl_dep' else '-prototypes'}-1.0', version : gst_req,\n"
               f"    fallback : ['gst-plugins-base', '{name}'], required: get_option('gl'))")
        assert old in text, name
        text = text.replace(old, old.replace(", required: get_option('gl')", ""))
    meson.write_text(text)


def patch_player_plugins(monorepo):
    base = monorepo / 'subprojects' / 'gst-plugins-base' / 'ext'

    theora = base / 'theora' / 'meson.build'
    text = theora.read_text()
    old = "theoraenc_dep = dependency('theoraenc', version : '>=1.1', required : get_option('theora'))"
    assert old in text
    text = text.replace(old, "theoraenc_dep = dependency('theoraenc', version : '>=1.1', required : false)")
    old = "theora_deps = []"
    assert old in text
    text = text.replace(old, "theora_deps = []\ntheora_cargs = []")
    old = "    theora_deps += theoraenc_dep"
    assert old in text
    text = text.replace(old, "    theora_deps += theoraenc_dep\n    theora_cargs += ['-DHAVE_THEORAENC']")
    old = "    c_args : gst_plugins_base_args,"
    new = "    c_args : gst_plugins_base_args + theora_cargs,"
    assert text.count(old) == 1
    theora.write_text(text.replace(old, new))

    source = base / 'theora' / 'gsttheora.c'
    text = source.read_text()
    assert '#include "gsttheoraenc.h"' in text
    text = text.replace('#include "gsttheoraenc.h"',
                        '#ifdef HAVE_THEORAENC\n#include "gsttheoraenc.h"\n#endif')
    old = "  ret |= GST_ELEMENT_REGISTER (theoraenc, plugin);"
    assert old in text
    source.write_text(text.replace(old, "#ifdef HAVE_THEORAENC\n" + old + "\n#endif"))

    vorbis = base / 'vorbis' / 'meson.build'
    text = vorbis.read_text()
    old = "vorbisenc_dep = dependency('vorbisenc', version : '>= 1.3.1', include_type: 'system',\n                           required : get_option('vorbis'))"
    assert old in text
    text = text.replace(old, "vorbisenc_dep = dependency('vorbisenc', version : '>= 1.3.1', include_type: 'system',\n                           required : false)")
    old = "  'gstvorbisenc.c',\n"
    assert old in text
    text = text.replace(old, "", 1)
    old = "if vorbis_dep.found()\n  vorbis_deps = [vorbis_dep]\n  if vorbisenc_dep.found()\n    vorbis_deps += vorbisenc_dep\n  endif"
    assert old in text
    text = text.replace(old, "if vorbis_dep.found()\n  vorbis_deps = [vorbis_dep]\n  vorbis_cargs = []\n  if vorbisenc_dep.found()\n    vorbis_deps += vorbisenc_dep\n    vorbis_sources += ['gstvorbisenc.c']\n    vorbis_cargs += ['-DHAVE_VORBISENC']\n  endif")
    old = "    c_args : gst_plugins_base_args,"
    assert text.count(old) == 1
    text = text.replace(old, "    c_args : gst_plugins_base_args + vorbis_cargs,")
    vorbis.write_text(text)

    source = base / 'vorbis' / 'gstvorbis.c'
    text = source.read_text()
    old = "  ret |= GST_ELEMENT_REGISTER (vorbisenc, plugin);"
    assert old in text
    source.write_text(text.replace(old, "#ifdef HAVE_VORBISENC\n" + old + "\n#endif"))
    print('patched')


def executable_scripts(root):
    """A subproject's generated tools are run from the build directory; a source that arrived
    without its executable bit leaves `configure_file` copying that, and Meson then cannot run
    it (glib-mkenums)."""
    for path in root.rglob('*'):
        if not path.is_file() or path.is_symlink() or os.access(path, os.X_OK):
            continue
        try:
            with path.open('rb') as stream:
                if stream.read(2) != b'#!':
                    continue
            path.chmod(path.stat().st_mode | 0o111)
        except OSError:
            continue


def plugin_files(prefix):
    """The plugin modules the install holds, by Mach-O or the host's own suffix."""
    suffix = '.dylib' if sys.platform == 'darwin' else '.so'
    return sorted((prefix / 'lib' / 'gstreamer-1.0').glob(f'libgst*{suffix}'))


def check_plugins(prefix, manifest, macos):
    wanted = set(manifest['plugins']['player'] + manifest['plugins']['decoders'] +
                 manifest['plugins']['render'] + manifest['plugins']['music'])
    mac_plugins = {name for names in MACOS_PLUGINS.values() for name in names}
    wanted = wanted | mac_plugins if macos else wanted - mac_plugins
    installed = {path.stem.removeprefix('libgst') for path in plugin_files(prefix)}
    if installed != wanted:
        raise BuildError('plugins differ from the manifest: '
                         f'extra {sorted(installed - wanted)}, missing {sorted(wanted - installed)}')
    say(f'{len(installed)} plugins, {prefix}')
    return installed


def write_manifest(out, prefix, manifest, archives):
    files = {}
    for path in sorted(prefix.rglob('*')):
        if path.is_file() and not path.is_symlink():
            files[str(path.relative_to(prefix))] = {
                'sha256': digest(path), 'bytes': path.stat().st_size}
    record = {
        'format': 1,
        'gstreamer': manifest.get('version', '1.28.9'),
        'sources': [{'name': entry['name'], 'url': entry['url'], 'sha256': entry['sha256']}
                    for entry in manifest['sources']],
        'prefix': str(prefix),
        'plugins': sorted(path.stem.removeprefix('libgst') for path in plugin_files(prefix)),
        'files': files,
    }
    (out / 'manifest.json').write_text(json.dumps(record, indent=1, sort_keys=True) + '\n')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('stage', choices=['build', 'plugins', 'sources'])
    parser.add_argument('out', type=Path)
    parser.add_argument('--cache', type=Path)
    parser.add_argument('--work', type=Path)
    args = parser.parse_args(argv)
    manifest = tomllib.loads(MANIFEST.read_text())
    if args.stage == 'sources':
        print(json.dumps(manifest['sources'], indent=1))
        return 0
    if args.stage == 'plugins':
        prefix = args.out.resolve() / 'prefix'
        print('\n'.join(path.stem.removeprefix('libgst') for path in plugin_files(prefix)))
        return 0
    out = args.out.resolve()
    work = (args.work or (out / 'build')).resolve()
    cache = (args.cache or Path(os.environ.get('TILO_GSTREAMER_SOURCE_CACHE', work / 'sources'))).resolve()
    cache.mkdir(parents=True, exist_ok=True)
    build(manifest, out, work, cache)
    # The build tree is the job's, not its output: a check keeps the install and nothing else.
    if not args.work:
        pass
    return 0


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (BuildError, subprocess.SubprocessError, OSError, KeyError) as error:
        print(f'gstreamer: {error}', file=sys.stderr)
        raise SystemExit(2)
