#!/usr/bin/env python3
"""Package already-built apps locally; never upload or create a Release."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import tempfile
import zipfile

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from castor_model_contract import require_source_models, require_app_models
from castor_privacy import check_private_home

ROOT = Path(__file__).resolve().parents[1]
PLATFORMS = ('macos_arm64', 'macos_x86_64', 'windows_x86_64')
LICENSES = ('LICENSE', 'THIRD_PARTY_NOTICES.md')
CREATION_WINDOW = 'UI'
CREATION_WINDOW_FILES = ('index.html', 'app.css', 'app.js')
SETUP_WINDOW = 'SetupUI'
SETUP_WINDOW_FILES = ('index.html', 'setup.css', 'setup.js')
WINDOWS_MODELS = ('AnimeFaceFeatures.onnx', 'AnimeFaceBoxHead.onnx', 'AnimeFaceLandmarks.onnx', 'AnimeSegmentation.onnx')
FEELINGS = ('neutral', 'happy', 'sad', 'angry', 'surprised', 'thoughtful', 'embarrassed', 'frustrated', 'jealous')
FEELINGS_LICENSES = ROOT/'scripts'/'feelings_licenses'
SEETHROUGH_LICENSES = ROOT/'scripts'/'seethrough_licenses'
SEETHROUGH_MODELS = ('PartsBody', 'PartsHead', 'PartsRefiner')
DEPTH_LICENSES = ROOT/'scripts'/'depth_licenses'


def folder_files(folder, allowed):
    """Regular files directly in `folder`, each accepted by `allowed(name)`."""
    files = []
    for p in sorted(folder.rglob('*')):
        relative = f'{folder.name}/{p.relative_to(folder).as_posix()}'
        if p.is_symlink() or not p.is_file() or p.parent != folder or not allowed(p.name):
            raise ValueError(f'Unexpected file in {folder.name}/: {relative}')
        valid_file(p)
        files.append((p, relative))
    return files


def valid_file(path, public_ca=False):
    if any(ord(char) < 32 for char in str(path)):
        raise ValueError("Control characters are not allowed in release filenames.")
    if path.is_symlink() or not path.is_file():
        raise ValueError(f'Only regular files are allowed: {path.name}')
    if path.suffix.lower() in {'.p12', '.p8', '.pem', '.key', '.cer', '.log'} and not public_ca:
        raise ValueError(f'Unexpected local data or secret file: {path.name}')
    if any(part in {'.git', '.env', '__pycache__', 'xcuserdata', '.DS_Store'} for part in path.parts):
        raise ValueError('Local files must not be included in a release.')


def put(z, source, name):
    info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.create_system = 3
    payload = source.read_bytes()
    suffix = Path(name).suffix.lower()
    if suffix in ('.command', '.cmd', '.ps1'):
        # Git on Windows may check out CRLF. A Mac .command must remain LF,
        # regardless of the OS preparing the common downloader ZIP.
        payload = payload.replace(b'\r\n', b'\n')
        if suffix != '.command': payload = payload.replace(b'\n', b'\r\n')
        mode = 0o755 if suffix == '.command' else 0o644
    else:
        mode = 0o755 if source.stat().st_mode & 0o111 or name == "Castor.app/Contents/MacOS/Castor" else 0o644
    info.external_attr = (stat.S_IFREG | mode) << 16
    z.writestr(info, payload)


def check_arch(binary, platform):
    data = binary.read_bytes()
    if platform.startswith('windows'):
        if data[:2] != b'MZ' or len(data) < 64:
            raise ValueError('Expected a Windows PE executable.')
        offset = struct.unpack_from('<I', data, 60)[0]
        if data[offset:offset+4] != b'PE\0\0' or len(data) < offset + 6 or struct.unpack_from('<H', data, offset+4)[0] != 0x8664:
            raise ValueError('Expected a Windows x64 executable.')
    else:
        # Thin Mach-O only, explicit architecture to avoid claiming unbuilt support.
        expected = 0x0100000c if platform.endswith('arm64') else 0x01000007
        if data[:4] != b'\xcf\xfa\xed\xfe' or len(data) < 8 or struct.unpack_from('<I', data, 4)[0] != expected:
            raise ValueError('Expected a thin Mach-O executable matching the selected Mac CPU.')


def installer_name(version, platform):
    return f'Castor-{version}-{platform}.dmg' if platform.startswith('macos') else f'Castor-{version}-{platform}-setup.exe'


def check_installer(path, platform):
    """A drag-to-Applications disk image (Mac) or an x64 setup program (Windows)."""
    if path.is_symlink() or not path.is_file():
        raise ValueError(f'Only regular files are allowed: {path.name}')
    if platform.startswith('macos'):
        data = path.read_bytes()
        # UDIF images end with a 512-byte 'koly' trailer.
        if path.suffix.lower() != '.dmg' or len(data) < 512 or data[-512:-508] != b'koly':
            raise ValueError('Expected a .dmg disk image for the Mac installer.')
    else:
        if path.suffix.lower() != '.exe':
            raise ValueError('Expected a setup .exe for the Windows installer.')
        check_arch(path, platform)


def zip_inventory(archive):
    """Every file a release ZIP installs, by path: its SHA-256 and size, and
    `executable` for files the ZIP marks runnable.

    An installer that reuses an already installed copy of a file gets its
    content right by the hash alone, but not its permission: a copy that lost
    its executable bit would still match. The flag lets it set and check the
    mode the release ships."""
    with zipfile.ZipFile(archive) as z:
        files = {}
        for info in z.infolist():
            if info.is_dir():
                continue
            item = {'sha256': hashlib.sha256(z.read(info)).hexdigest(), 'bytes': info.file_size}
            if (info.external_attr >> 16) & 0o111:
                item['executable'] = True
            files[info.filename] = item
        return files


def previous_inventory(previous, group, platform):
    """The file list of the same package in an earlier release folder, or None.

    `previous` is the output folder of an earlier prepare run (or the assets
    downloaded from that Release). Its own file list is used when it has one;
    older releases are read from their ZIP. Hashes are checked against the
    earlier manifest, so a damaged earlier folder never shapes a patch."""
    if previous is None:
        return None
    manifest = json.loads((previous/'castor-downloads.json').read_text(encoding='utf-8'))
    entry = (manifest.get('platforms', {}) if group == 'app' else manifest.get('components', {}).get(group, {})).get(platform)
    if not entry:
        return None
    listed = entry.get('inventory')
    if listed and (previous/listed['asset']).is_file():
        data = (previous/listed['asset']).read_bytes()
        if hashlib.sha256(data).hexdigest() != listed['sha256']:
            raise ValueError(f'Previous file list does not match its manifest: {listed["asset"]}')
        return json.loads(data)['files']
    archive = previous/entry['asset']
    if not archive.is_file():
        return None
    if hashlib.sha256(archive.read_bytes()).hexdigest() != entry['sha256']:
        raise ValueError(f'Previous package does not match its manifest: {entry["asset"]}')
    return zip_inventory(archive)


def add_update_files(stage, archive, entry, old_files):
    """Write the file list (and, against `old_files`, a patch ZIP) for one package.

    An installer that already has a file with the same SHA-256 copies it
    locally; only files with new content come from the patch. The installer
    checks every assembled file against this list and falls back to the full
    ZIP on any difference."""
    files = zip_inventory(archive)
    listing = {'schema': 1, 'files': files}
    stem = archive.name[:-len('.zip')]
    if old_files is not None:
        known = {item['sha256'] for item in old_files.values()}
        changed = sorted(name for name, item in files.items() if item['sha256'] not in known)
        listing['patch'] = changed
        if changed:
            patch = stage/f'{stem}-patch.zip'
            with zipfile.ZipFile(archive) as source, zipfile.ZipFile(patch, 'w') as z:
                for name in changed:
                    z.writestr(source.getinfo(name), source.read(name))
            entry['patch'] = {'asset': patch.name, 'sha256': hashlib.sha256(patch.read_bytes()).hexdigest(),
                              'bytes': patch.stat().st_size}
    listed = stage/f'{stem}.files.json'
    listed.write_text(json.dumps(listing, indent=1, sort_keys=True)+'\n', encoding='utf-8')
    entry['inventory'] = {'asset': listed.name, 'sha256': hashlib.sha256(listed.read_bytes()).hexdigest(),
                          'bytes': listed.stat().st_size}


def check_feelings(source, platforms):
    """The optional feeling model folder: feelings.json, tokenizer.json and the
    platform model (CastorFeelings.mlmodelc or .mlpackage for Mac,
    CastorFeelings.onnx for Windows). Nothing else from the folder is packaged."""
    source = source.resolve()
    if not source.is_dir():
        raise ValueError('The feeling model input must be a directory.')
    for name in ('feelings.json', 'tokenizer.json'):
        valid_file(source/name)
    description = json.loads((source/'feelings.json').read_text(encoding='utf-8'))
    if not description.get('feelings') or any(f not in FEELINGS for f in description['feelings']):
        raise ValueError('feelings.json names a feeling Castor does not know.')
    if json.loads((source/'tokenizer.json').read_text(encoding='utf-8')).get('model', {}).get('type') != 'Unigram':
        raise ValueError('tokenizer.json must be the Unigram tokenizer of the feeling model.')
    if any(p.startswith('macos') for p in platforms):
        if not (source/'CastorFeelings.mlmodelc').is_dir() and not (source/'CastorFeelings.mlpackage').is_dir():
            raise ValueError('The Mac feeling model needs CastorFeelings.mlmodelc or CastorFeelings.mlpackage.')
    if 'windows_x86_64' in platforms:
        valid_file(source/'CastorFeelings.onnx')
    for name in ('ruri-v3-70m-Apache-2.0-LICENSE.txt', 'modernbert-ja-70m-LICENSE.txt'):
        valid_file(FEELINGS_LICENSES/name)
    return source


def feelings_files(source, platform, build):
    """(file, name in the ZIP) for one platform; the Mac model is compiled into
    `build` when only the package is given."""
    files = [(source/'feelings.json', 'feelings.json'), (source/'tokenizer.json', 'tokenizer.json')]
    if platform.startswith('macos'):
        compiled = source/'CastorFeelings.mlmodelc'
        if not compiled.is_dir():
            compiled = build/'CastorFeelings.mlmodelc'
            if not compiled.is_dir():
                subprocess.run(['xcrun', 'coremlcompiler', 'compile', str(source/'CastorFeelings.mlpackage'), str(build)],
                               check=True, stdout=subprocess.DEVNULL)
        for p in sorted(compiled.rglob('*')):
            if p.is_symlink():
                raise ValueError('Review feeling model symlinks before packaging.')
            if p.is_file():
                valid_file(p)
                files.append((p, 'CastorFeelings.mlmodelc/'+p.relative_to(compiled).as_posix()))
    else:
        files.append((source/'CastorFeelings.onnx', 'CastorFeelings.onnx'))
    files.extend((p, 'licenses/'+p.name) for p in sorted(FEELINGS_LICENSES.glob('*.txt')))
    files.extend((ROOT/name, name) for name in LICENSES)
    return files


def check_see_through(source, platforms):
    """The optional 3D component folder written by
    Arils/Tools/PartDecomposerModels/export_coreml.py: parts.json and the three
    part models (compiled .mlmodelc for Mac, .onnx for Windows). Nothing else
    from the folder is packaged."""
    source = source.resolve()
    if not source.is_dir():
        raise ValueError('The 3D component input must be a directory.')
    valid_file(source/'parts.json')
    description = json.loads((source/'parts.json').read_text(encoding='utf-8'))
    if description.get('format') != 1 or description.get('name') != 'CastorSeeThrough':
        raise ValueError('parts.json is not a CastorSeeThrough description of format 1.')
    for i, model in enumerate(SEETHROUGH_MODELS):
        spec = description[('body', 'head', 'refiner')[i]]
        if spec.get('model') != model+'.mlmodelc' or spec.get('onnx') != model+'.onnx':
            raise ValueError(f'parts.json must name {model}.mlmodelc and {model}.onnx.')
        if any(p.startswith('macos') for p in platforms) and not (source/(model+'.mlmodelc')).is_dir():
            raise ValueError(f'The Mac 3D component needs {model}.mlmodelc.')
        if 'windows_x86_64' in platforms:
            valid_file(source/(model+'.onnx'))
    check_licenses(SEETHROUGH_LICENSES, '3D')
    return source


def see_through_files(source, platform):
    """(file, name in the ZIP) for one platform."""
    files = [(source/'parts.json', 'parts.json')]
    for model in SEETHROUGH_MODELS:
        if platform.startswith('macos'):
            compiled = source/(model+'.mlmodelc')
            for p in sorted(compiled.rglob('*')):
                if p.is_symlink():
                    raise ValueError('Review 3D model symlinks before packaging.')
                if p.is_file():
                    valid_file(p)
                    files.append((p, model+'.mlmodelc/'+p.relative_to(compiled).as_posix()))
        else:
            files.append((source/(model+'.onnx'), model+'.onnx'))
    # Only the models' own terms: Castor's MIT LICENSE would read as if it
    # covered the weights, which carry the Open RAIL terms instead.
    files.extend((p, 'licenses/'+p.name) for p in sorted(SEETHROUGH_LICENSES.glob('*.txt')))
    return files


def check_licenses(folder, what):
    for name in (folder/'REQUIRED').read_text(encoding='utf-8').split():
        if not (folder/name).is_file():
            raise ValueError(f'Add the reviewed license text scripts/{folder.name}/{name} before packaging {what}.')
        valid_file(folder/name)


def check_depth(source, platforms):
    """The optional depth component folder written by
    Arils/Tools/PartDecomposerModels/export_depth.py: depth.json and
    PartsDepth (.mlmodelc for Mac, .onnx for Windows). An untrained export is
    refused. Nothing else from the folder is packaged."""
    source = source.resolve()
    if not source.is_dir():
        raise ValueError('The depth component input must be a directory.')
    valid_file(source/'depth.json')
    description = json.loads((source/'depth.json').read_text(encoding='utf-8'))
    if description.get('format') != 1 or description.get('name') != 'CastorDepth':
        raise ValueError('depth.json is not a CastorDepth description of format 1.')
    if 'untrained' in str(description.get('version', '')):
        raise ValueError('depth.json describes an untrained wiring check; export the trained model.')
    if description.get('model') != 'PartsDepth.mlmodelc' or description.get('onnx') != 'PartsDepth.onnx':
        raise ValueError('depth.json must name PartsDepth.mlmodelc and PartsDepth.onnx.')
    if any(p.startswith('macos') for p in platforms) and not (source/'PartsDepth.mlmodelc').is_dir():
        raise ValueError('The Mac depth component needs PartsDepth.mlmodelc.')
    if 'windows_x86_64' in platforms:
        valid_file(source/'PartsDepth.onnx')
    check_licenses(DEPTH_LICENSES, 'the depth model')
    return source


def depth_files(source, platform):
    """(file, name in the ZIP) for one platform."""
    files = [(source/'depth.json', 'depth.json')]
    if platform.startswith('macos'):
        compiled = source/'PartsDepth.mlmodelc'
        for p in sorted(compiled.rglob('*')):
            if p.is_symlink():
                raise ValueError('Review depth model symlinks before packaging.')
            if p.is_file():
                valid_file(p)
                files.append((p, 'PartsDepth.mlmodelc/'+p.relative_to(compiled).as_posix()))
    else:
        files.append((source/'PartsDepth.onnx', 'PartsDepth.onnx'))
    files.extend((p, 'licenses/'+p.name) for p in sorted(DEPTH_LICENSES.glob('*.txt')))
    files.extend((ROOT/name, name) for name in LICENSES)
    return files


# The 3D models carry their own terms (Open RAIL), so Castor's Release does
# not carry them: the manifest points at one pinned revision of their Hugging
# Face repository. Setup accepts no other place (DesktopInstaller.hostedURL).
HOSTED_SEETHROUGH = re.compile(r'https://huggingface\.co/Takenoko12345678/i-See-through/resolve/[0-9a-f]{40}/castor/')


def prepare(output, version, apps, setups=None, neural_helpers=None, installers=None, previous=None, feelings=None,
            see_through=None, depth=None, see_through_hosted=None):
    previous = previous.resolve() if previous else None
    if see_through_hosted is not None and (not see_through or not HOSTED_SEETHROUGH.fullmatch(see_through_hosted)):
        raise ValueError('--see-through-hosted needs --see-through and a https://huggingface.co/Takenoko12345678/'
                         'i-See-through/resolve/<40-hex revision>/castor/ address.')
    if previous is not None and not (previous/'castor-downloads.json').is_file():
        raise ValueError('The previous release folder needs its castor-downloads.json.')
    setups = setups or {}
    installers = installers or {}
    for platform, source in installers.items():
        if platform not in PLATFORMS:
            raise ValueError('Unexpected installer platform.')
        check_installer(source.resolve(), platform)
    neural_helpers = neural_helpers or {}
    feelings = check_feelings(feelings, apps) if feelings else None
    see_through = check_see_through(see_through, apps) if see_through else None
    depth = check_depth(depth, apps) if depth else None
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._-]{0,63}', version):
        raise ValueError('Version must be a simple Release name.')
    if not apps:
        raise ValueError('Provide at least one built app.')
    output = output.resolve()
    if output.exists() or output == ROOT or ROOT in output.parents:
        raise ValueError('Choose a new output folder outside the repository.')
    # Validate all inputs before creating any output.
    payloads = {}
    for platform, source in apps.items():
        source = source.resolve()
        if not source.is_dir():
            raise ValueError('App input must be a directory.')
        if platform.startswith('macos'):
            if source.name != 'Castor.app':
                raise ValueError('Expected Castor.app.')
            require_app_models(source)
            check_private_home(source)
            info = plistlib.loads((source/'Contents/Info.plist').read_bytes())
            if info.get('CFBundleExecutable') != 'Castor':
                raise ValueError('Unexpected macOS app executable.')
            check_arch(source/'Contents/MacOS/Castor', platform)
            files = []
            for p in sorted(source.rglob('*')):
                if p.is_symlink():
                    raise ValueError('Review app symlinks before packaging.')
                if p.is_file():
                    valid_file(p)
                    files.append((p, 'Castor.app/'+p.relative_to(source).as_posix()))
        else:
            check_arch(source/'CastorPet.exe', platform)
            files = []
            for p in sorted(source.iterdir()):
                # Only an explicit runtime directory: executable and DLLs, no pets/configs/debug data.
                if p.name in ('CastorPet.exe','CastorSetup.exe','Castor.ico') or p.suffix.lower() == '.dll':
                    valid_file(p)
                    files.append((p, p.name))
                elif p.name in LICENSES:
                    valid_file(p)
                elif p.name == CREATION_WINDOW and p.is_dir() and not p.is_symlink():
                    files.extend(folder_files(p, lambda name: name in CREATION_WINDOW_FILES))
                elif p.name == SETUP_WINDOW and p.is_dir() and not p.is_symlink():
                    files.extend(folder_files(p, lambda name: name in SETUP_WINDOW_FILES))
                elif p.name == 'models' and p.is_dir() and not p.is_symlink():
                    files.extend(folder_files(p, lambda name: name in WINDOWS_MODELS))
                elif p.name == 'licenses' and p.is_dir() and not p.is_symlink():
                    files.extend(folder_files(p, lambda name: name.endswith('.txt')))
                else:
                    raise ValueError(f'Unexpected Windows runtime file: {p.name}')
            if not any(p.name.lower() == 'swiftcore.dll' for p, _ in files):
                raise ValueError('Include the redistributable Swift runtime DLLs beside CastorPet.exe.')
            names = {name for _, name in files}
            if 'WebView2Loader.dll' not in names or any(f'{CREATION_WINDOW}/{n}' not in names for n in CREATION_WINDOW_FILES):
                raise ValueError('Include the creation window (WebView2Loader.dll and the UI folder) beside CastorPet.exe.')
            if 'onnxruntime.dll' not in names or any(f'models/{n}' not in names for n in WINDOWS_MODELS):
                raise ValueError('Include the ML models (models/*.onnx) and onnxruntime.dll; see build-castor-windows-models.py.')
            files.extend((ROOT/'download'/name, name) for name in ('Start-Castor.cmd', 'Start-Castor.ps1'))
        files.extend((ROOT/name, name) for name in LICENSES)
        payloads[platform] = files
    setup_payloads = {}
    for platform, source in setups.items():
        if platform not in PLATFORMS:
            raise ValueError('Unexpected setup platform.')
        source = source.resolve()
        if platform.startswith('macos'):
            if source.name != 'CastorSetup.app' or plistlib.loads((source/'Contents/Info.plist').read_bytes()).get('CFBundleExecutable') != 'CastorSetup':
                raise ValueError('Expected the native CastorSetup.app.')
            check_arch(source/'Contents/MacOS/CastorSetup', platform)
            check_private_home(source)
            files = []
            for p in sorted(source.rglob('*')):
                if p.is_symlink():
                    raise ValueError('Setup symlinks require review.')
                if p.is_file():
                    valid_file(p);files.append((p,'CastorSetup.app/'+p.relative_to(source).as_posix()))
        else:
            check_arch(source/'CastorSetup.exe', platform)
            files = []
            for p in sorted(source.iterdir()):
                if p.name in ('CastorSetup.exe','Castor.ico') or p.suffix.lower() == '.dll':
                    valid_file(p);files.append((p,p.name))
                elif p.name == SETUP_WINDOW and p.is_dir() and not p.is_symlink():
                    files.extend(folder_files(p, lambda name: name in SETUP_WINDOW_FILES))
                elif p.name == 'licenses' and p.is_dir() and not p.is_symlink():
                    files.extend(folder_files(p, lambda name: name.endswith('.txt')))
                elif p.name not in LICENSES:
                    raise ValueError(f'Unexpected setup runtime file: {p.name}')
            if not any(p.name.lower() == 'swiftcore.dll' for p,_ in files):
                raise ValueError('The GUI setup needs its own Swift runtime DLLs.')
            names = {name for _, name in files}
            if 'WebView2Loader.dll' not in names or any(f'{SETUP_WINDOW}/{n}' not in names for n in SETUP_WINDOW_FILES):
                raise ValueError('Include the setup wizard (WebView2Loader.dll and the SetupUI folder) beside CastorSetup.exe.')
        files.extend((ROOT/name,name) for name in LICENSES)
        setup_payloads[platform] = files
    helper_payloads = {}
    for helper_platform, helper_source in neural_helpers.items():
        if helper_platform not in PLATFORMS:
            raise ValueError('Unexpected helper platform')
        helper_source = helper_source.resolve()
        executable = helper_source/'CastorNeuralTTS.app/Contents/MacOS/CastorNeuralTTS' if helper_platform.startswith('macos') else helper_source/'CastorNeuralTTS.exe'
        if not helper_source.is_dir() or not executable.is_file():
            raise ValueError('Built GUI Neural TTS helper is required')
        check_arch(executable,helper_platform)
        if helper_platform.startswith('macos'): check_private_home(helper_source)
        files = []
        for file in helper_source.rglob('*'):
            if file.is_symlink(): raise ValueError('Review helper symlinks before packaging')
            if file.is_file():
                relative = file.relative_to(helper_source).as_posix()
                allowed = relative.startswith('CastorNeuralTTS.app/') if helper_platform.startswith('macos') else relative == 'CastorNeuralTTS.exe' or relative.startswith(('_internal/','licenses/'))
                if not allowed and relative not in ('LICENSE','THIRD_PARTY_NOTICES.md'):
                    raise ValueError('Unexpected helper file: '+relative)
                public_ca = relative in ('_internal/certifi/cacert.pem','CastorNeuralTTS.app/Contents/Resources/certifi/cacert.pem','CastorNeuralTTS.app/Contents/Frameworks/certifi/cacert.pem')
                if public_ca:
                    certificate = file.read_bytes()
                    if len(certificate)>1024*1024 or b'PRIVATE KEY' in certificate or b'BEGIN CERTIFICATE' not in certificate:
                        raise ValueError('Unexpected CA trust bundle')
                    import ssl
                    ssl.create_default_context(cafile=str(file))
                valid_file(file,public_ca=public_ca)
                files.append((file,relative))
        for name in ('LICENSE','THIRD_PARTY_NOTICES.md'):
            if not any(relative == name for _,relative in files): files.append((ROOT/name,name))
        helper_payloads[helper_platform] = files
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='castor-release-', dir=output.parent) as temp:
        stage = Path(temp)
        manifest = {'schema': 1, 'version': version, 'platforms': {}}
        if setup_payloads:
            manifest['setup'] = {}
        for platform, files in payloads.items():
            name = f'Castor-{version}-{platform}.zip'
            archive = stage/name
            with zipfile.ZipFile(archive, 'w') as z:
                for source, relative in files:
                    put(z, source, relative)
            manifest['platforms'][platform] = {
                'asset': name, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(),
                'bytes': archive.stat().st_size,
            }
            add_update_files(stage, archive, manifest['platforms'][platform], previous_inventory(previous, 'app', platform))
        for platform, files in setup_payloads.items():
            name = f'CastorSetup-{version}-{platform}.zip'
            archive = stage/name
            with zipfile.ZipFile(archive, 'w') as z:
                for source, relative in files:
                    put(z,source,relative)
            manifest['setup'][platform] = {'asset':name,'sha256':hashlib.sha256(archive.read_bytes()).hexdigest(),'bytes':archive.stat().st_size}
        if helper_payloads:
            manifest['components'] = {'NeuralTTS': {}}
        for helper_platform, files in helper_payloads.items():
            name = f'CastorNeuralTTS-{version}-{helper_platform}.zip'
            archive = stage/name
            with zipfile.ZipFile(archive,'w') as z:
                for source, relative in files: put(z,source,relative)
            manifest['components']['NeuralTTS'][helper_platform] = {'asset':name,'sha256':hashlib.sha256(archive.read_bytes()).hexdigest(),'bytes':archive.stat().st_size}
            add_update_files(stage, archive, manifest['components']['NeuralTTS'][helper_platform], previous_inventory(previous, 'NeuralTTS', helper_platform))
        if feelings:
            # The same model for every platform being released; Mac and Windows differ only in format.
            manifest.setdefault('components', {})['Feelings'] = {}
            with tempfile.TemporaryDirectory(prefix='castor-feelings-', dir=output.parent) as build:
                for platform in apps:
                    name = f'CastorFeelings-{version}-{platform}.zip'
                    archive = stage/name
                    with zipfile.ZipFile(archive, 'w') as z:
                        for source, relative in feelings_files(feelings, platform, Path(build)):
                            put(z, source, relative)
                    entry = {'asset': name, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(), 'bytes': archive.stat().st_size}
                    manifest['components']['Feelings'][platform] = entry
                    add_update_files(stage, archive, entry, previous_inventory(previous, 'Feelings', platform))
        if see_through:
            # The same part models for every platform being released; Core ML on Mac, ONNX on Windows.
            manifest.setdefault('components', {})['SeeThrough'] = {}
            if see_through_hosted:
                # Named by the models' own version and written beside the Release
                # folder, to be uploaded to the Hugging Face folder the address names.
                # The ZIPs are reproducible, so a later run gives the same bytes.
                models = json.loads((see_through/'parts.json').read_text(encoding='utf-8')).get('version', '')
                if not isinstance(models, str) or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._-]{0,63}', models):
                    raise ValueError('parts.json needs a simple version to name the hosted 3D packages.')
                hosted = Path(temp)/'huggingface'
                hosted.mkdir()
            for platform in apps:
                name = f'CastorSeeThrough-{models if see_through_hosted else version}-{platform}.zip'
                archive = (hosted if see_through_hosted else stage)/name
                with zipfile.ZipFile(archive, 'w') as z:
                    for source, relative in see_through_files(see_through, platform):
                        put(z, source, relative)
                entry = {'asset': name, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(), 'bytes': archive.stat().st_size}
                if see_through_hosted:
                    entry['url'] = see_through_hosted+name
                manifest['components']['SeeThrough'][platform] = entry
                if not see_through_hosted:
                    add_update_files(stage, archive, entry, previous_inventory(previous, 'SeeThrough', platform))
        if depth:
            # A separate component, so the depth model can be replaced without the part models.
            manifest.setdefault('components', {})['Depth'] = {}
            for platform in apps:
                name = f'CastorDepth-{version}-{platform}.zip'
                archive = stage/name
                with zipfile.ZipFile(archive, 'w') as z:
                    for source, relative in depth_files(depth, platform):
                        put(z, source, relative)
                entry = {'asset': name, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(), 'bytes': archive.stat().st_size}
                manifest['components']['Depth'][platform] = entry
                add_update_files(stage, archive, entry, previous_inventory(previous, 'Depth', platform))
        if installers:
            manifest['installers'] = {}
        for platform, source in installers.items():
            name = installer_name(version, platform)
            shutil.copy2(source.resolve(), stage/name)
            manifest['installers'][platform] = {'asset': name, 'sha256': hashlib.sha256((stage/name).read_bytes()).hexdigest(),
                                                'bytes': (stage/name).stat().st_size}
        (stage/'castor-downloads.json').write_text(json.dumps(manifest, indent=2)+'\n', encoding='utf-8')
        with zipfile.ZipFile(stage/'Castor-Downloader.zip', 'w') as z:
            for name in ('Castor-Download.command', 'Castor-Download.cmd', 'Castor-Download.ps1'):
                put(z, ROOT/'download'/name, name)
        # Exclusive output reservation; never merge into an existing output.
        hosted_output = output.with_name(output.name+'-huggingface')
        if see_through_hosted and hosted_output.exists():
            raise ValueError(f'{hosted_output} already exists.')
        output.mkdir()
        for p in stage.iterdir():
            if not (see_through_hosted and p.name == 'huggingface'):
                os.rename(p, output/p.name)
        if see_through_hosted:
            hosted_output.mkdir()
            for p in (Path(temp)/'huggingface').iterdir():
                os.rename(p, hosted_output/p.name)
            print(f'3D packages for {see_through_hosted} are in {hosted_output}; upload them there unchanged.')
    print(f'Prepared {len(apps)} platform(s) in {output}')
    print('No Release, upload, authentication or visibility was changed.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version', required=True)
    parser.add_argument('--output', type=Path, required=True, help='New folder outside the checkout')
    parser.add_argument('--feelings', type=Path,
                        help='Feeling model folder (feelings.json, tokenizer.json, CastorFeelings.mlpackage/.mlmodelc and/or .onnx); adds the optional Feelings component')
    parser.add_argument('--see-through', type=Path,
                        help='3D component folder from export_coreml.py (parts.json, Parts*.mlmodelc and/or Parts*.onnx); adds the optional SeeThrough component')
    parser.add_argument('--see-through-hosted', metavar='URL',
                        help='With --see-through: the Hugging Face folder https://huggingface.co/Takenoko12345678/i-See-through/'
                             'resolve/<revision>/castor/ the 3D packages are downloaded from; they are written to <output>-huggingface '
                             'instead of the Release')
    parser.add_argument('--depth', type=Path,
                        help='Depth component folder from export_depth.py (depth.json, PartsDepth.mlmodelc and/or .onnx); adds the optional Depth component')
    parser.add_argument('--previous', type=Path,
                        help='Folder of the previous release (its castor-downloads.json and assets); adds patch ZIPs with only the changed files')
    for p in PLATFORMS:
        parser.add_argument('--'+p.replace('_', '-'), dest=p, type=Path,
                            help='Built Castor.app (Mac) or flat executable + runtime DLL directory (Windows)')
        parser.add_argument('--neural-helper-'+p.replace('_','-'),dest='neural_helper_'+p,type=Path,help='Built GUI Neural TTS helper payload directory')
        parser.add_argument('--installer-'+p.replace('_','-'),dest='installer_'+p,type=Path,
                            help='Drag-to-Applications .dmg (Mac) or setup .exe (Windows)')
        parser.add_argument('--setup-'+p.replace('_','-'),dest='setup_'+p,type=Path,
                            help='Native GUI setup app (Mac) or setup executable + DLL directory (Windows)')
    args = parser.parse_args()
    try:
        prepare(args.output, args.version, {p: getattr(args, p) for p in PLATFORMS if getattr(args, p)},
                {p: getattr(args,'setup_'+p) for p in PLATFORMS if getattr(args,'setup_'+p)},
                {p: getattr(args,'neural_helper_'+p) for p in PLATFORMS if getattr(args,'neural_helper_'+p)},
                {p: getattr(args,'installer_'+p) for p in PLATFORMS if getattr(args,'installer_'+p)},
                args.previous, args.feelings, args.see_through, args.depth, args.see_through_hosted)
    except (ValueError, OSError, KeyError, plistlib.InvalidFileException, subprocess.CalledProcessError) as error:
        parser.exit(1, f'error: {error}\n')


if __name__ == '__main__':
    main()
