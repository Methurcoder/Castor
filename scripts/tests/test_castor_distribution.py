"""Offline checks for packaging and native downloaders; no GitHub writes or app launches."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('release', ROOT/'scripts/prepare-castor-release.py')
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)
PWSH = shutil.which('pwsh')


class DistributionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='castor-distribution-test-')
        self.base = Path(self.temp.name)
        self.mac = self.base/'Castor.app'
        (self.mac/'Contents/MacOS').mkdir(parents=True)
        (self.mac/'Contents/Info.plist').write_bytes(plistlib.dumps({'CFBundleExecutable': 'Castor'}))
        executable = self.mac/'Contents/MacOS/Castor'
        executable.write_bytes(struct.pack('<II', 0xfeedfacf, 0x0100000c))
        executable.chmod(0o755)
        from castor_model_contract import required_app_models
        for model in required_app_models(self.mac):
            (model/'weights').mkdir(parents=True)
            for name in ('coremldata.bin','model.mil','weights/weight.bin'):
                (model/name).write_bytes(b'compiled-model fixture; structural check only')
        self.windows = self.base/'windows'
        self.windows.mkdir()
        data = bytearray(128)
        data[:2] = b'MZ'
        struct.pack_into('<I', data, 60, 64)
        data[64:68] = b'PE\0\0'
        struct.pack_into('<H', data, 68, 0x8664)
        (self.windows/'CastorPet.exe').write_bytes(data)
        (self.windows/'swiftCore.dll').write_bytes(b'test-runtime')
        (self.windows/'WebView2Loader.dll').write_bytes(b'loader fixture')
        (self.windows/'Castor.ico').write_bytes(b'icon fixture')
        self.page = self.windows/release.CREATION_WINDOW
        self.page.mkdir(parents=True)
        for name in release.CREATION_WINDOW_FILES:
            (self.page/name).write_text('page fixture')
        (self.windows/'onnxruntime.dll').write_bytes(b'runtime fixture')
        (self.windows/'models').mkdir()
        for name in release.WINDOWS_MODELS:
            (self.windows/'models'/name).write_bytes(b'model fixture')
        (self.windows/'licenses').mkdir()
        (self.windows/'licenses'/'onnxruntime-LICENSE.txt').write_text('license fixture')
        self.output = self.base/'release'

    def tearDown(self):
        self.temp.cleanup()

    def package(self):
        release.prepare(self.output, 'local-test', {'macos_arm64': self.mac, 'windows_x86_64': self.windows})
        return json.loads((self.output/'castor-downloads.json').read_text())

    def test_mac_distribution_requires_all_four_complete_models(self):
        from castor_model_contract import required_app_models
        models=required_app_models(self.mac)
        for missing in models:
            backup=missing.with_name(missing.name+".backup")
            missing.rename(backup)
            try:
                with self.assertRaises(ValueError):
                    release.prepare(self.output,'missing-model',{'macos_arm64':self.mac})
                self.assertFalse(self.output.exists())
            finally:
                backup.rename(missing)
        models[0].joinpath('weights/weight.bin').write_bytes(b'')
        with self.assertRaises(ValueError):
            release.prepare(self.output,'empty-model',{'macos_arm64':self.mac})
        self.assertFalse(self.output.exists())

    def test_local_mac_home_path_in_binary_is_rejected(self):
        from castor_privacy import check_private_home
        root=self.base/'private-check';root.mkdir()
        binary=root/'app'
        home='/'+'Users'+'/'+'private-builder'
        binary.write_bytes(b'code'+(home+'/project').encode()+b'code')
        with self.assertRaises(ValueError): check_private_home(root,home=home)
        binary.write_bytes(b'code'+(home+'/project').encode('utf-16le'))
        with self.assertRaises(ValueError): check_private_home(root,home=home)
        binary.write_bytes(b'code/Castor/relative-source-file')
        check_private_home(root,home=home)

    def test_source_model_preflight_rejects_fresh_checkout(self):
        from castor_model_contract import require_source_models
        with self.assertRaisesRegex(ValueError,'Required compiled model'):
            require_source_models(self.base/'fresh-checkout')

    def test_speech_builder_requires_exact_version_license_text(self):
        spec = importlib.util.spec_from_file_location('speech_builder', ROOT/'scripts/build-castor-neural-helper.py')
        builder = importlib.util.module_from_spec(spec); spec.loader.exec_module(builder)
        supplements = self.base/'licenses'; supplements.mkdir()
        item = {'name':'fixture','version':'1.0','files':[]}
        with self.assertRaisesRegex(ValueError,'Required license text'):
            builder.license_sources(item, supplements)
        (supplements/'fixture-2.0-LICENSE.txt').write_text('wrong version')
        with self.assertRaises(ValueError): builder.license_sources(item, supplements)
        license = supplements/'fixture-1.0-LICENSE.txt'; license.write_text('upstream license')
        notices = supplements/'fixture-1.0-NOTICES.txt'; notices.write_text('upstream notices')
        self.assertEqual(builder.license_sources(item, supplements), [str(license),str(notices)])
        existing = self.base/'wheel-license'; existing.write_text('wheel license')
        item['files']=[str(existing)]
        self.assertEqual(builder.license_sources(item, supplements), [str(existing),str(notices)])

    def test_optional_neural_helper_has_separate_manifest_hash_and_payload(self):
        helper=self.base/'helper';helper.mkdir()
        shutil.copy2(self.windows/'CastorPet.exe',helper/'CastorNeuralTTS.exe')
        (helper/'_internal').mkdir()
        (helper/'_internal/python312.dll').write_bytes(b'runtime fixture')
        (helper/'_internal/base_library.zip').write_bytes(b'stdlib fixture')
        release.prepare(self.output,'helper-test',{'windows_x86_64':self.windows},neural_helpers={'windows_x86_64':helper})
        manifest=json.loads((self.output/'castor-downloads.json').read_text())
        entry=manifest['components']['NeuralTTS']['windows_x86_64']
        data=(self.output/entry['asset']).read_bytes()
        self.assertEqual(entry['sha256'],hashlib.sha256(data).hexdigest())
        with zipfile.ZipFile(self.output/entry['asset']) as archive:
            self.assertIn('CastorNeuralTTS.exe',archive.namelist())
            self.assertIn('_internal/base_library.zip',archive.namelist())
            self.assertNotIn('CastorPet.exe',archive.namelist())
    def test_optional_neural_helper_rejects_extra_user_files(self):
        helper=self.base/'helper';helper.mkdir()
        shutil.copy2(self.windows/'CastorPet.exe',helper/'CastorNeuralTTS.exe')
        (helper/'MyPet.json').write_text('{}')
        with self.assertRaises(ValueError):
            release.prepare(self.output,'helper-test',{'windows_x86_64':self.windows},neural_helpers={'windows_x86_64':helper})
        self.assertFalse(self.output.exists())

    def feeling_model(self):
        model = self.base/'feelings'
        (model/'CastorFeelings.mlmodelc/weights').mkdir(parents=True)
        (model/'CastorFeelings.mlmodelc/model.mil').write_text('mil fixture')
        (model/'CastorFeelings.mlmodelc/weights/weight.bin').write_bytes(b'weights fixture')
        (model/'CastorFeelings.onnx').write_bytes(b'onnx fixture')
        (model/'feelings.json').write_text(json.dumps({'feelings': list(release.FEELINGS), 'max_tokens': 128}))
        (model/'tokenizer.json').write_text(json.dumps({'model': {'type': 'Unigram', 'vocab': []}}))
        (model/'tokenizer_fixtures.json').write_text('[]')
        return model

    def test_optional_feeling_model_is_a_data_component_per_platform(self):
        release.prepare(self.output, 'v2', {'macos_arm64': self.mac, 'windows_x86_64': self.windows}, feelings=self.feeling_model())
        manifest = json.loads((self.output/'castor-downloads.json').read_text())
        components = manifest['components']['Feelings']
        self.assertEqual(set(components), {'macos_arm64', 'windows_x86_64'})
        for platform, entry in components.items():
            self.assertEqual(entry['asset'], f'CastorFeelings-v2-{platform}.zip')
            self.assertEqual(entry['sha256'], hashlib.sha256((self.output/entry['asset']).read_bytes()).hexdigest())
            self.assertIn('inventory', entry)
            with zipfile.ZipFile(self.output/entry['asset']) as z:
                names = set(z.namelist())
            self.assertTrue({'feelings.json', 'tokenizer.json', 'LICENSE', 'THIRD_PARTY_NOTICES.md',
                             'licenses/ruri-v3-70m-Apache-2.0-LICENSE.txt', 'licenses/modernbert-ja-70m-LICENSE.txt'} <= names)
            # Only the platform's own model; development files stay out.
            self.assertNotIn('tokenizer_fixtures.json', names)
            if platform.startswith('macos'):
                self.assertIn('CastorFeelings.mlmodelc/weights/weight.bin', names)
                self.assertNotIn('CastorFeelings.onnx', names)
            else:
                self.assertEqual({n for n in names if n.startswith('CastorFeelings')}, {'CastorFeelings.onnx'})
        later = self.base/'later'
        release.prepare(later, 'v3', {'windows_x86_64': self.windows}, previous=self.output, feelings=self.base/'feelings')
        entry = json.loads((later/'castor-downloads.json').read_text())['components']['Feelings']['windows_x86_64']
        # The same model: nothing to download beyond the file list.
        self.assertNotIn('patch', entry)
        self.assertEqual(json.loads((later/entry['inventory']['asset']).read_text())['patch'], [])

    def see_through_model(self):
        model = self.base/'seethrough'
        spec = {}
        for part, name in (('body', 'PartsBody'), ('head', 'PartsHead'), ('refiner', 'PartsRefiner')):
            (model/f'{name}.mlmodelc/weights').mkdir(parents=True)
            (model/f'{name}.mlmodelc/model.mil').write_text('mil fixture')
            (model/f'{name}.mlmodelc/weights/weight.bin').write_bytes(b'weights fixture')
            (model/f'{name}.onnx').write_bytes(b'onnx fixture')
            spec[part] = {'model': f'{name}.mlmodelc', 'onnx': f'{name}.onnx'}
        (model/'parts.json').write_text(json.dumps({'format': 1, 'name': 'CastorSeeThrough', **spec}))
        (model/'export.log').write_text('development file')
        return model

    def see_through_licenses(self, *names):
        folder = self.base/'seethrough_licenses'
        folder.mkdir()
        (folder/'REQUIRED').write_text('a-LICENSE.txt\nb-LICENSE.txt\n')
        for name in names:
            (folder/name).write_text('license fixture')
        return folder

    def test_optional_3d_component_is_a_data_component_per_platform(self):
        licenses = self.see_through_licenses('a-LICENSE.txt', 'b-LICENSE.txt')
        original = release.SEETHROUGH_LICENSES
        release.SEETHROUGH_LICENSES = licenses
        try:
            release.prepare(self.output, 'v2', {'macos_arm64': self.mac, 'windows_x86_64': self.windows},
                            see_through=self.see_through_model())
        finally:
            release.SEETHROUGH_LICENSES = original
        components = json.loads((self.output/'castor-downloads.json').read_text())['components']['SeeThrough']
        self.assertEqual(set(components), {'macos_arm64', 'windows_x86_64'})
        for platform, entry in components.items():
            self.assertEqual(entry['asset'], f'CastorSeeThrough-v2-{platform}.zip')
            self.assertIn('inventory', entry)
            with zipfile.ZipFile(self.output/entry['asset']) as z:
                names = set(z.namelist())
            self.assertTrue({'parts.json', 'licenses/a-LICENSE.txt', 'licenses/b-LICENSE.txt'} <= names)
            # Castor's own MIT terms do not cover the models.
            self.assertFalse({'LICENSE', 'THIRD_PARTY_NOTICES.md'} & names)
            self.assertNotIn('export.log', names)
            if platform.startswith('macos'):
                self.assertIn('PartsRefiner.mlmodelc/weights/weight.bin', names)
                self.assertFalse(any(n.endswith('.onnx') for n in names))
            else:
                self.assertEqual({n for n in names if n.startswith('Parts')},
                                 {'PartsBody.onnx', 'PartsHead.onnx', 'PartsRefiner.onnx'})

    def test_3d_component_can_point_at_a_pinned_hugging_face_folder(self):
        licenses = self.see_through_licenses('a-LICENSE.txt', 'b-LICENSE.txt')
        original = release.SEETHROUGH_LICENSES
        release.SEETHROUGH_LICENSES = licenses
        model = self.see_through_model()
        description = json.loads((model/'parts.json').read_text())
        (model/'parts.json').write_text(json.dumps({**description, 'version': '2026.12.12-r2'}))
        base = 'https://huggingface.co/Takenoko12345678/i-See-through/resolve/'+'0123456789abcdef'*2+'01234567/castor/'
        try:
            for bad in (base.replace('/castor/', '/'), base.replace('0123456789abcdef'*2+'01234567', 'main'),
                        base.replace('Takenoko12345678', 'someone'), 'https://github.com/Methurcoder/Castor/releases/download/v2/'):
                with self.assertRaisesRegex(ValueError, 'see-through-hosted'):
                    release.prepare(self.output, 'v2', {'windows_x86_64': self.windows}, see_through=model, see_through_hosted=bad)
            self.assertFalse(self.output.exists())
            release.prepare(self.output, 'v2', {'macos_arm64': self.mac, 'windows_x86_64': self.windows},
                            see_through=model, see_through_hosted=base)
            again = self.base/'again'
            release.prepare(again, 'v2', {'macos_arm64': self.mac, 'windows_x86_64': self.windows},
                            see_through=model, see_through_hosted=base)
        finally:
            release.SEETHROUGH_LICENSES = original
        hosted = self.output.with_name(self.output.name+'-huggingface')
        components = json.loads((self.output/'castor-downloads.json').read_text())['components']['SeeThrough']
        for platform, entry in components.items():
            name = f'CastorSeeThrough-2026.12.12-r2-{platform}.zip'
            self.assertEqual(entry['asset'], name)
            self.assertEqual(entry['url'], base+name)
            self.assertNotIn('inventory', entry)
            # Not a Release asset: it goes to Hugging Face, byte for byte as listed.
            self.assertFalse((self.output/name).exists())
            self.assertEqual(hashlib.sha256((hosted/name).read_bytes()).hexdigest(), entry['sha256'])
            self.assertEqual((hosted/name).read_bytes(), (again.with_name('again-huggingface')/name).read_bytes())
        self.assertEqual(sorted(p.name for p in hosted.iterdir()), sorted(f'CastorSeeThrough-2026.12.12-r2-{p}.zip' for p in components))

    def test_3d_component_needs_the_reviewed_license_texts(self):
        licenses = self.see_through_licenses('a-LICENSE.txt')
        original = release.SEETHROUGH_LICENSES
        release.SEETHROUGH_LICENSES = licenses
        try:
            with self.assertRaisesRegex(ValueError, 'b-LICENSE.txt'):
                release.prepare(self.output, 'v2', {'windows_x86_64': self.windows}, see_through=self.see_through_model())
        finally:
            release.SEETHROUGH_LICENSES = original
        self.assertFalse(self.output.exists())

    def depth_model(self, version='2026.12.12'):
        model = self.base/'depth'
        (model/'PartsDepth.mlmodelc/weights').mkdir(parents=True)
        (model/'PartsDepth.mlmodelc/model.mil').write_text('mil fixture')
        (model/'PartsDepth.mlmodelc/weights/weight.bin').write_bytes(b'weights fixture')
        (model/'PartsDepth.onnx').write_bytes(b'onnx fixture')
        (model/'depth.json').write_text(json.dumps({'format': 1, 'name': 'CastorDepth', 'version': version,
                                                    'model': 'PartsDepth.mlmodelc', 'onnx': 'PartsDepth.onnx'}))
        return model

    def with_depth_licenses(self, *names):
        folder = self.base/'depth_licenses'
        folder.mkdir()
        (folder/'REQUIRED').write_text('a-LICENSE.txt\n')
        for name in names:
            (folder/name).write_text('license fixture')
        original = release.DEPTH_LICENSES
        release.DEPTH_LICENSES = folder
        self.addCleanup(setattr, release, 'DEPTH_LICENSES', original)

    def test_optional_depth_is_its_own_component_beside_3d(self):
        self.with_depth_licenses('a-LICENSE.txt')
        release.prepare(self.output, 'v2', {'macos_arm64': self.mac, 'windows_x86_64': self.windows}, depth=self.depth_model())
        components = json.loads((self.output/'castor-downloads.json').read_text())['components']
        self.assertNotIn('SeeThrough', components)
        self.assertEqual(set(components['Depth']), {'macos_arm64', 'windows_x86_64'})
        for platform, entry in components['Depth'].items():
            self.assertEqual(entry['asset'], f'CastorDepth-v2-{platform}.zip')
            with zipfile.ZipFile(self.output/entry['asset']) as z:
                names = set(z.namelist())
            self.assertTrue({'depth.json', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'licenses/a-LICENSE.txt'} <= names)
            if platform.startswith('macos'):
                self.assertIn('PartsDepth.mlmodelc/weights/weight.bin', names)
                self.assertNotIn('PartsDepth.onnx', names)
            else:
                self.assertEqual({n for n in names if n.startswith('Parts')}, {'PartsDepth.onnx'})

    def test_depth_refuses_an_untrained_export_and_missing_licenses(self):
        self.with_depth_licenses()
        with self.assertRaisesRegex(ValueError, 'a-LICENSE.txt'):
            release.prepare(self.output, 'v2', {'windows_x86_64': self.windows}, depth=self.depth_model())
        shutil.rmtree(self.base/'depth')
        with self.assertRaisesRegex(ValueError, 'untrained'):
            release.prepare(self.output, 'v2', {'windows_x86_64': self.windows},
                            depth=self.depth_model('2026.12.12-untrained'))
        self.assertFalse(self.output.exists())

    def test_feeling_model_rejects_unknown_feelings(self):
        model = self.feeling_model()
        (model/'feelings.json').write_text(json.dumps({'feelings': ['happy', 'grumpy']}))
        with self.assertRaisesRegex(ValueError, 'does not know'):
            release.prepare(self.output, 'v2', {'windows_x86_64': self.windows}, feelings=model)
        self.assertFalse(self.output.exists())

    def test_common_launchers_have_os_correct_newlines_and_stable_modes(self):
        for suffix, expected, mode in [('.command', b'first\nsecond\n', 0o755),
                                       ('.cmd', b'first\r\nsecond\r\n', 0o644),
                                       ('.ps1', b'first\r\nsecond\r\n', 0o644)]:
            archives = []
            for index, newline in enumerate((b'\n', b'\r\n')):
                source = self.base/('script-'+str(index)+suffix)
                source.write_bytes(b'first'+newline+b'second'+newline)
                source.chmod(0o644 if index==0 else 0o755)
                archive = self.base/('launch-'+str(index)+suffix+'.zip')
                name = 'Castor-Download'+suffix
                with zipfile.ZipFile(archive,'w') as z: release.put(z,source,name)
                with zipfile.ZipFile(archive) as z:
                    self.assertEqual(z.read(name),expected)
                    self.assertEqual(z.getinfo(name).external_attr >> 16 & 0o777,mode)
                archives.append(archive.read_bytes())
            self.assertEqual(archives[0],archives[1])

    def test_update_file_lists_and_patches_carry_only_changed_files(self):
        first = self.base/'first'
        release.prepare(first, 'v1', {'macos_arm64': self.mac, 'windows_x86_64': self.windows})
        old = json.loads((first/'castor-downloads.json').read_text())
        for entry in old['platforms'].values():
            listed = first/entry['inventory']['asset']
            self.assertEqual(entry['inventory']['sha256'], hashlib.sha256(listed.read_bytes()).hexdigest())
            files = json.loads(listed.read_text())['files']
            with zipfile.ZipFile(first/entry['asset']) as z:
                self.assertEqual(set(files), {i.filename for i in z.infolist() if not i.is_dir()})
                for name, item in files.items():
                    self.assertEqual(item['sha256'], hashlib.sha256(z.read(name)).hexdigest())
                    # Runnable files say so, so a reused copy can be given its mode back.
                    runnable = bool((z.getinfo(name).external_attr >> 16) & 0o111)
                    self.assertEqual(item.get('executable', False), runnable)
            if entry['asset'].startswith('Castor-v1-macos'):
                self.assertTrue(files['Castor.app/Contents/MacOS/Castor'].get('executable'))
            self.assertNotIn('patch', entry)
        (self.windows/'UI'/'app.js').write_text('changed page')
        second = self.base/'second'
        release.prepare(second, 'v2', {'macos_arm64': self.mac, 'windows_x86_64': self.windows}, previous=first)
        manifest = json.loads((second/'castor-downloads.json').read_text())
        windows = manifest['platforms']['windows_x86_64']
        listing = json.loads((second/windows['inventory']['asset']).read_text())
        self.assertEqual(listing['patch'], ['UI/app.js'])
        patch = second/windows['patch']['asset']
        self.assertEqual(patch.name, 'Castor-v2-windows_x86_64-patch.zip')
        self.assertEqual(windows['patch']['sha256'], hashlib.sha256(patch.read_bytes()).hexdigest())
        with zipfile.ZipFile(patch) as z:
            self.assertEqual(z.namelist(), ['UI/app.js'])
            self.assertEqual(z.read('UI/app.js'), b'changed page')
        # Nothing new on the Mac: an empty patch list and no patch asset.
        mac = manifest['platforms']['macos_arm64']
        self.assertEqual(json.loads((second/mac['inventory']['asset']).read_text())['patch'], [])
        self.assertNotIn('patch', mac)
        # A damaged earlier folder never shapes a patch.
        (first/old['platforms']['windows_x86_64']['inventory']['asset']).write_text('{}')
        with self.assertRaises(ValueError):
            release.prepare(self.base/'third', 'v3', {'windows_x86_64': self.windows}, previous=first)
        self.assertFalse((self.base/'third').exists())

    def test_packages_have_matching_hashes_architectures_licenses_and_launchers(self):
        manifest = self.package()
        for platform, asset in manifest['platforms'].items():
            data = (self.output/asset['asset']).read_bytes()
            self.assertEqual(asset['bytes'], len(data))
            self.assertEqual(asset['sha256'], hashlib.sha256(data).hexdigest())
            with zipfile.ZipFile(self.output/asset['asset']) as z:
                self.assertIn('LICENSE', z.namelist())
                self.assertIn('THIRD_PARTY_NOTICES.md', z.namelist())
                if platform.startswith('macos'):
                    self.assertTrue(z.getinfo('Castor.app/Contents/MacOS/Castor').external_attr >> 16 & 0o111)
                else:
                    self.assertIn('Start-Castor.cmd', z.namelist())
        with zipfile.ZipFile(self.output/'Castor-Downloader.zip') as z:
            self.assertEqual(len(z.namelist()), 3)
            self.assertFalse(any(n.endswith('.exe') or n.endswith('.app') for n in z.namelist()))

    def test_native_gui_setup_packages_include_their_own_runtime_and_hashes(self):
        setup_mac = self.base/'CastorSetup.app'
        (setup_mac/'Contents/MacOS').mkdir(parents=True)
        (setup_mac/'Contents/Info.plist').write_bytes(plistlib.dumps({'CFBundleExecutable':'CastorSetup'}))
        shutil.copy2(self.mac/'Contents/MacOS/Castor',setup_mac/'Contents/MacOS/CastorSetup')
        setup_windows = self.base/'setup-windows'
        setup_windows.mkdir()
        shutil.copy2(self.windows/'CastorPet.exe',setup_windows/'CastorSetup.exe')
        shutil.copy2(self.windows/'swiftCore.dll',setup_windows/'swiftCore.dll')
        with self.assertRaises(ValueError):
            release.prepare(self.output,'local-test',{'windows_x86_64':self.windows},{'windows_x86_64':setup_windows})
        self.assertFalse(self.output.exists())
        shutil.copy2(self.windows/'WebView2Loader.dll',setup_windows/'WebView2Loader.dll')
        (setup_windows/release.SETUP_WINDOW).mkdir()
        for name in release.SETUP_WINDOW_FILES:
            (setup_windows/release.SETUP_WINDOW/name).write_text('page fixture')
        release.prepare(self.output,'local-test',{'macos_arm64':self.mac,'windows_x86_64':self.windows},
                        {'macos_arm64':setup_mac,'windows_x86_64':setup_windows})
        manifest=json.loads((self.output/'castor-downloads.json').read_text())
        for platform,asset in manifest['setup'].items():
            archive=self.output/asset['asset']
            self.assertEqual(asset['sha256'],hashlib.sha256(archive.read_bytes()).hexdigest())
            with zipfile.ZipFile(archive) as z:
                self.assertIn('LICENSE',z.namelist())
                if platform.startswith('macos'):
                    self.assertIn('CastorSetup.app/Contents/MacOS/CastorSetup',z.namelist())
                else:
                    self.assertIn('CastorSetup.exe',z.namelist())
                    self.assertIn('swiftCore.dll',z.namelist())
                    self.assertNotIn('CastorPet.exe',z.namelist())
                    self.assertIn(f'{release.SETUP_WINDOW}/index.html',z.namelist())

    def test_mac_setup_payload_rejects_local_home_path(self):
        setup_mac = self.base/'CastorSetup.app'
        (setup_mac/'Contents/MacOS').mkdir(parents=True)
        (setup_mac/'Contents/Info.plist').write_bytes(plistlib.dumps({'CFBundleExecutable':'CastorSetup'}))
        binary = setup_mac/'Contents/MacOS/CastorSetup'
        # Path.home() reads USERPROFILE on Windows and HOME elsewhere.
        home = str(Path('/Users/private-builder'))
        binary.write_bytes(struct.pack('<II', 0xfeedfacf, 0x0100000c) + b'code' + (home+'/CastorSetup').encode() + b'code')
        binary.chmod(0o755)
        with mock.patch.dict(os.environ, {'HOME': home, 'USERPROFILE': home}):
            with self.assertRaisesRegex(ValueError, 'Local home path'):
                release.prepare(self.output, 'local-test', {'macos_arm64': self.mac}, {'macos_arm64': setup_mac})
        self.assertFalse(self.output.exists())

    def test_installers_are_checked_named_and_hashed(self):
        dmg = self.base/'Castor.dmg'
        dmg.write_bytes(b'image' * 200 + b'koly' + bytes(508))
        setup_exe = self.base/'setup.exe'
        shutil.copy2(self.windows/'CastorPet.exe', setup_exe)
        release.prepare(self.output, 'local-test', {'macos_arm64': self.mac}, installers={'macos_arm64': dmg, 'windows_x86_64': setup_exe})
        manifest = json.loads((self.output/'castor-downloads.json').read_text())
        self.assertEqual(manifest['installers']['macos_arm64']['asset'], 'Castor-local-test-macos_arm64.dmg')
        self.assertEqual(manifest['installers']['windows_x86_64']['asset'], 'Castor-local-test-windows_x86_64-setup.exe')
        for asset in manifest['installers'].values():
            self.assertEqual(asset['sha256'], hashlib.sha256((self.output/asset['asset']).read_bytes()).hexdigest())

    def test_rejects_installers_of_the_wrong_kind(self):
        not_dmg = self.base/'Castor.dmg'
        not_dmg.write_bytes(b'not a disk image' * 64)
        with self.assertRaises(ValueError):
            release.prepare(self.output, 'local-test', {'macos_arm64': self.mac}, installers={'macos_arm64': not_dmg})
        self.assertFalse(self.output.exists())

    def native_extraction_diagnosis(self,archive,environment):
        """Setup reports only that PowerShell's Expand-Archive failed. Run it
        again the same way (without PSModulePath, as Setup does), and Setup
        once with a plain path, to show why."""
        probe_environment={key:value for key,value in environment.items() if key.upper()!='PSMODULEPATH'}
        system=Path(os.environ.get('SystemRoot',r'C:\Windows'))
        powershell=system/'System32/WindowsPowerShell/v1.0/powershell.exe'
        literal=lambda path:"'"+str(path).replace("'","''")+"'"
        plain=self.base/'plain.zip'
        shutil.copy2(archive,plain)
        setup=subprocess.run([os.environ['CASTOR_SETUP_EXE'],'--check-extract',str(plain),str(self.base/'plain-setup')],capture_output=True,timeout=30,env=environment)
        report=[f"Setup with a plain path: exit {setup.returncode} {(setup.stdout+setup.stderr).decode('utf-8','replace').strip()}"]
        for label,source,folder in (('the same paths',archive,self.base/"日本語's probe folder"),('a plain path',plain,self.base/'plain-probe')):
            script=("[Console]::OutputEncoding=[Text.Encoding]::UTF8;'PowerShell '+$PSVersionTable.PSVersion;"
                    "'Language mode '+$ExecutionContext.SessionState.LanguageMode;Get-ExecutionPolicy -List|Out-String;"
                    "Get-Command Expand-Archive|ForEach-Object {'Expand-Archive from '+$_.Source+' '+$_.Version};"
                    "$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue';"
                    f"Expand-Archive -LiteralPath {literal(source)} -DestinationPath {literal(folder)}")
            probe=subprocess.run([str(powershell),'-NoProfile','-NonInteractive','-Command',script],capture_output=True,timeout=60,env=probe_environment)
            report.append(f"PowerShell Expand-Archive with {label}: exit {probe.returncode}\n{(probe.stdout+probe.stderr).decode('utf-8','replace').strip()}")
        return '\n'+'\n'.join(report)

    @unittest.skipUnless(sys.platform == 'win32' and os.environ.get('CASTOR_SETUP_EXE'), 'Native Windows setup executable is required')
    def test_gui_setup_native_extraction_handles_spaces_unicode_and_quotes(self):
        # The ZIP that release packaging really builds, so the installer's own
        # checks (PackageZIP) and the packaging rules can never drift apart.
        release.prepare(self.output, 'local-test', {'windows_x86_64': self.windows})
        archive=self.base/"Castor 日本語's package.zip"
        shutil.copy2(next(self.output.glob('Castor-*-windows_x86_64.zip')), archive)
        destination=self.base/"日本語's app folder"
        environment=os.environ.copy()
        for key in list(environment):
            if key.upper().startswith('SWIFT') or key.upper() in {'SDKROOT','INCLUDE','LIB','LIBPATH'}:
                environment.pop(key,None)
        system=Path(os.environ.get('SystemRoot',r'C:\Windows'))
        environment['PATH']=os.pathsep.join([str(system/'System32'),str(system/'System32/WindowsPowerShell/v1.0')])
        # As when Setup is started from PowerShell 7: 7's modules come first in
        # PSModulePath, and Windows PowerShell 5.1 cannot run their Expand-Archive.
        # (Python on Windows keeps environment names in upper case.)
        seven=Path(os.environ.get('ProgramFiles',r'C:\Program Files'))/'PowerShell/7/Modules'
        if seven.is_dir():
            environment['PSMODULEPATH']=os.pathsep.join(filter(None,[str(seven),environment.get('PSMODULEPATH')]))
        # Bytes, not text: Setup writes UTF-8, which the runner's code page (cp1252) cannot decode.
        result=subprocess.run([os.environ['CASTOR_SETUP_EXE'],'--check-extract',str(archive),str(destination)],capture_output=True,timeout=30,env=environment)
        output=(result.stdout+result.stderr).decode('utf-8','replace')
        if result.returncode!=0:
            try: output+=self.native_extraction_diagnosis(archive,environment)
            except Exception as error: output+=f'\nDiagnosis failed: {error!r}'
        self.assertEqual(result.returncode,0,output)
        self.assertEqual((destination/'CastorPet.exe').read_bytes(),(self.windows/'CastorPet.exe').read_bytes())
        self.assertEqual((destination/'swiftCore.dll').read_bytes(),b'test-runtime')
        for name in release.WINDOWS_MODELS:
            self.assertTrue((destination/'models'/name).is_file())
        self.assertTrue((destination/release.CREATION_WINDOW/'index.html').is_file())

    def test_rejects_wrong_cpu_before_output(self):
        with self.assertRaises(ValueError):
            release.prepare(self.output, 'test', {'macos_x86_64': self.mac})
        self.assertFalse(self.output.exists())

    def test_rejects_missing_runtime_and_personal_pet_files(self):
        (self.windows/'swiftCore.dll').unlink()
        with self.assertRaises(ValueError):
            release.prepare(self.output, 'test', {'windows_x86_64': self.windows})
        (self.windows/'swiftCore.dll').write_bytes(b'test')
        (self.windows/'CastorPet.json').write_text('{}')
        with self.assertRaises(ValueError):
            release.prepare(self.output, 'test', {'windows_x86_64': self.windows})
        self.assertFalse(self.output.exists())

    def test_windows_runtime_ships_the_creation_window_and_nothing_else(self):
        self.package()
        archive = next(self.output.glob('*windows_x86_64*.zip'))
        with zipfile.ZipFile(archive) as z:
            names = z.namelist()
        self.assertIn('WebView2Loader.dll', names)
        for name in release.CREATION_WINDOW_FILES:
            self.assertIn(f'{release.CREATION_WINDOW}/{name}', names)
        shutil.rmtree(self.output)
        (self.page/'notes.txt').write_text('stray')
        with self.assertRaises(ValueError):
            self.package()
        (self.page/'notes.txt').unlink()
        (self.page/'app.js').unlink()
        with self.assertRaises(ValueError):
            self.package()
        self.assertFalse(self.output.exists())

    def test_windows_runtime_requires_exactly_the_ml_models(self):
        self.package()
        archive = next(self.output.glob('*windows_x86_64*.zip'))
        with zipfile.ZipFile(archive) as z:
            names = z.namelist()
        self.assertIn('onnxruntime.dll', names)
        self.assertIn('licenses/onnxruntime-LICENSE.txt', names)
        for name in release.WINDOWS_MODELS:
            self.assertIn(f'models/{name}', names)
        shutil.rmtree(self.output)
        (self.windows/'models'/'Other.onnx').write_bytes(b'stray')
        with self.assertRaises(ValueError):
            self.package()
        (self.windows/'models'/'Other.onnx').unlink()
        (self.windows/'models'/'AnimeSegmentation.onnx').unlink()
        with self.assertRaises(ValueError):
            self.package()
        self.assertFalse(self.output.exists())

    def test_shipped_pages_match_what_installers_accept(self):
        # Installers since v1.0.0 (b) accept exactly these files; adding one blocks updating from them.
        pages = {release.CREATION_WINDOW: (ROOT/'CastorDesktop/Sources/CastorPet/UI', release.CREATION_WINDOW_FILES),
                 release.SETUP_WINDOW: (ROOT/'CastorDesktop/Sources/CastorSetup/SetupUI', release.SETUP_WINDOW_FILES)}
        for name, (folder, allowed) in pages.items():
            self.assertEqual(sorted(p.name for p in folder.iterdir()), sorted(allowed), name)

    def test_rejects_symlinks_and_existing_output(self):
        (self.mac/'Contents/link').symlink_to('/tmp')
        with self.assertRaises(ValueError):
            release.prepare(self.output, 'test', {'macos_arm64': self.mac})
        (self.mac/'Contents/link').unlink()
        self.output.mkdir()
        marker = self.output/'keep'
        marker.write_text('existing')
        with self.assertRaises(ValueError):
            release.prepare(self.output, 'test', {'macos_arm64': self.mac})
        self.assertEqual(marker.read_text(), 'existing')

    def setup_release(self, corrupt=False):
        self.package()
        if corrupt:
            manifest_path = self.output/'castor-downloads.json'
            manifest = json.loads(manifest_path.read_text())
            for asset in manifest['platforms'].values():
                asset['sha256'] = '0'*64
            manifest_path.write_text(json.dumps(manifest))
        assets = ['castor-downloads.json', 'Castor-local-test-macos_arm64.zip', 'Castor-local-test-windows_x86_64.zip']
        metadata = {'tag_name': 'local-test', 'draft': False, 'prerelease': False, 'assets': [
            {'id': i+1, 'name': name, 'browser_download_url': 'https://github.com/Methurcoder/Castor/releases/download/local-test/'+name}
            for i, name in enumerate(assets)]}
        (self.output/'release.json').write_text(json.dumps(metadata))
        self.home = self.base/'home'
        self.home.mkdir(exist_ok=True)
        self.log = self.base/'fetches'

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_downloads_only_its_app_and_cleans_up(self):
        self.run_mac()

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_rejects_hash_mismatch(self):
        self.run_mac(corrupt=True)

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_preserves_existing_install(self):
        self.run_mac(existing=True)

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_replaces_the_link_to_a_version_kept_in_applications(self):
        # Setup up to v1.0.0 kept versions in ~/Applications and linked Castor.app to one.
        apps = self.base/'home/Applications'
        old = apps/'Castor-v1.0.0-macos_arm64/Castor.app'
        old.mkdir(parents=True)
        (apps/'Castor.app').symlink_to(old)
        self.run_mac()
        # The old folder is left to CastorSetup, which moves it to the Trash.
        self.assertTrue(old.is_dir())

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_keeps_a_copy_of_castor_app_in_applications(self):
        copy = self.base/'home/Applications/Castor.app/Contents'
        copy.mkdir(parents=True)
        self.run_mac(keeps_link=True)
        self.assertTrue(copy.is_dir())
        self.assertFalse(copy.parent.is_symlink())

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_keeps_a_link_to_an_app_elsewhere(self):
        elsewhere = self.base/'elsewhere/Castor.app'
        elsewhere.mkdir(parents=True)
        link = self.base/'home/Applications/Castor.app'
        link.parent.mkdir(parents=True)
        link.symlink_to(elsewhere)
        self.run_mac(keeps_link=True)
        self.assertEqual(os.readlink(link), str(elsewhere))

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_replaces_a_relative_link_to_an_older_version(self):
        # Older links may store the target relative to ~/Applications, and the
        # old version folder may already be gone.
        apps = self.base/'home/Applications'
        apps.mkdir(parents=True)
        link = apps/'Castor.app'
        link.symlink_to('Castor-v1.0.0-macos_arm64/Castor.app')
        self.run_mac()
        target = self.home/'Library/Application Support/Castor/Versions/Castor-local-test-macos_arm64'
        self.assertEqual(os.readlink(link), str(target/'Castor.app'))

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_replaces_a_relative_link_into_the_versions_folder(self):
        apps = self.base/'home/Applications'
        apps.mkdir(parents=True)
        link = apps/'Castor.app'
        link.symlink_to('../Library/Application Support/Castor/Versions/Castor-v0.9-macos_arm64/Castor.app')
        self.run_mac()
        target = self.home/'Library/Application Support/Castor/Versions/Castor-local-test-macos_arm64'
        self.assertEqual(os.readlink(link), str(target/'Castor.app'))

    @unittest.skipUnless(sys.platform == 'darwin', 'Native macOS launcher requires macOS')
    def test_mac_failed_copy_leaves_no_partial_install_and_can_retry(self):
        self.setup_release()
        result = self.invoke_mac(self.mac_binaries(fail_copy=True))
        self.assertNotEqual(result.returncode, 0, result.stdout+result.stderr)
        base = self.home/'Library/Application Support/Castor/Versions'
        target = base/'Castor-local-test-macos_arm64'
        # No partial target and no staging folder from the interrupted copy.
        self.assertFalse(target.exists())
        self.assertEqual(list(base.iterdir()), [])
        self.assertFalse((self.home/'Applications/Castor.app').exists())
        # The next run installs the same version instead of reporting it installed.
        result = self.invoke_mac(self.mac_binaries())
        self.assertEqual(result.returncode, 0, result.stdout+result.stderr)
        self.assertTrue((target/'Castor.app/Contents/MacOS/Castor').is_file())
        self.assertEqual(os.readlink(self.home/'Applications/Castor.app'), str(target/'Castor.app'))

    def mac_binaries(self, fail_copy=False):
        binaries = self.base/'bin'
        if binaries.exists():
            shutil.rmtree(binaries)
        binaries.mkdir()
        for name, body in {'uname': 'echo Darwin', 'sw_vers': 'echo 26.5',
                           'sysctl': 'echo 1', 'open': 'exit 0'}.items():
            p = binaries/name
            p.write_text('#!/bin/sh\n'+body+'\n')
            p.chmod(0o755)
        curl = binaries/'curl'
        curl.write_text('#!'+sys.executable+'\n'+'''import os, sys, shutil
from pathlib import Path
args=sys.argv[1:]; url=next(a for a in args if a.startswith('https:'))
name='release.json' if url.endswith('/latest') else url.rsplit('/',1)[-1]
with open(os.environ['TEST_LOG'],'a') as f: f.write(name+'\\n')
shutil.copyfile(Path(os.environ['TEST_RELEASE'])/name, args[args.index('-o')+1])
''')
        curl.chmod(0o755)
        if fail_copy:
            cp = binaries/'cp'
            cp.write_text('#!/bin/sh\nfor last; do :; done\nmkdir -p "$last"\nprintf partial > "$last/partial"\nexit 1\n')
            cp.chmod(0o755)
        return binaries

    def invoke_mac(self, binaries):
        tmp = self.base/'tmp'
        tmp.mkdir(exist_ok=True)
        env = dict(os.environ, HOME=str(self.home), TMPDIR=str(tmp), PATH=str(binaries)+':/usr/bin:/bin:/usr/sbin',
                   TEST_LOG=str(self.log), TEST_RELEASE=str(self.output))
        result = subprocess.run(['/bin/bash', str(ROOT/'download/Castor-Download.command')], env=env, capture_output=True, text=True)
        self.assertFalse(any(tmp.iterdir()), result.stdout+result.stderr)
        base = self.home/'Library/Application Support/Castor/Versions'
        if base.exists():
            self.assertFalse(any(p.name.startswith('.castor-stage') for p in base.iterdir()), result.stdout+result.stderr)
        return result

    def run_mac(self, corrupt=False, existing=False, keeps_link=False):
        self.setup_release(corrupt)
        binaries = self.mac_binaries()
        target = self.home/'Library/Application Support/Castor/Versions/Castor-local-test-macos_arm64'
        apps = self.home/'Applications'
        if existing:
            target.mkdir(parents=True)
            (target/'keep').write_text('existing')
        result = self.invoke_mac(binaries)
        self.assertEqual(result.returncode == 0, not (corrupt or existing), result.stdout+result.stderr)
        self.assertNotIn('windows', self.log.read_text())
        if corrupt:
            self.assertFalse(target.exists())
        elif existing:
            self.assertEqual((target/'keep').read_text(), 'existing')
        else:
            self.assertTrue((target/'Castor.app/Contents/MacOS/Castor').is_file())
            if not keeps_link:
                # Launchpad lists every app in ~/Applications: one link there, nothing else new.
                self.assertEqual(os.readlink(apps/'Castor.app'), str(target/'Castor.app'))
                self.assertEqual(sorted(p.name for p in apps.iterdir() if not p.name.startswith('Castor-v')), ['Castor.app'])
        if existing or corrupt:
            self.assertFalse((apps/'Castor.app').is_symlink())

    @unittest.skipUnless(PWSH, 'PowerShell runtime is required for this check')
    def test_windows_public_download_flow(self):
        self.run_windows()

    @unittest.skipUnless(PWSH, 'PowerShell runtime is required for this check')
    def test_windows_private_binary_download_flow(self):
        self.run_windows(private=True)

    @unittest.skipUnless(PWSH, 'PowerShell runtime is required for this check')
    def test_windows_rejects_hash_mismatch(self):
        self.run_windows(corrupt=True)

    @unittest.skipUnless(PWSH, 'PowerShell runtime is required for this check')
    def test_windows_preserves_existing_install(self):
        self.run_windows(existing=True)

    def run_windows(self, private=False, corrupt=False, existing=False):
        self.setup_release(corrupt)
        script = (ROOT/'download/Castor-Download.ps1').read_text()
        # Isolate just the install root for a non-Windows host; production has no test hooks.
        script = script.replace("[Environment]::GetFolderPath('LocalApplicationData')", "$env:TEST_HOME")
        copy = self.base/'download.ps1'
        copy.write_text(script)
        wrapper = self.base/'check.ps1'
        mocks = '''
$env:OS='Windows_NT'; $env:PROCESSOR_ARCHITECTURE='AMD64'; $env:PROCESSOR_ARCHITEW6432=''
function Invoke-RestMethod { param($Uri); Get-Content -Raw (Join-Path $env:TEST_RELEASE 'release.json') | ConvertFrom-Json }
function Invoke-WebRequest { param([switch]$UseBasicParsing,$Uri,$OutFile)
    $name=$Uri.Split('/')[-1]; Add-Content $env:TEST_LOG $name
    Copy-Item -LiteralPath (Join-Path $env:TEST_RELEASE $name) -Destination $OutFile
}
function Start-Process { param($FilePath,$ArgumentList); if ($FilePath -ne 'explorer.exe') { throw 'Unexpected process' } }
'''
        if private:
            mocks += '''
function gh {
    $global:LASTEXITCODE=0
    switch ($args[0]) {
        'auth' { return }
        'api' { Get-Content -Raw (Join-Path $env:TEST_RELEASE 'release.json'); return }
        'release' {
            $name=$args[[Array]::IndexOf($args,'--pattern')+1]; $dir=$args[[Array]::IndexOf($args,'--dir')+1]
            Add-Content $env:TEST_LOG $name
            Copy-Item -LiteralPath (Join-Path $env:TEST_RELEASE $name) -Destination (Join-Path $dir $name); return
        }
        default { throw 'Unexpected gh call' }
    }
}
'''
        else:
            mocks += "function Get-Command { param($Name,$ErrorAction); if ($Name -ne 'gh') { throw 'Unexpected command' } }\n"
        wrapper.write_text(mocks+"& $env:TEST_SCRIPT\nexit $LASTEXITCODE\n")
        target = self.home/'Programs/Castor/Castor-local-test-windows_x86_64'
        if existing:
            target.mkdir(parents=True)
            (target/'keep').write_text('existing')
        env = dict(os.environ, TEST_HOME=str(self.home), TEST_RELEASE=str(self.output), TEST_SCRIPT=str(copy), TEST_LOG=str(self.log))
        result = subprocess.run([PWSH, '-NoProfile', '-File', str(wrapper)], env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, not (corrupt or existing), result.stdout+result.stderr)
        self.assertNotIn('macos', self.log.read_text())
        if corrupt:
            self.assertFalse(target.exists())
        elif existing:
            self.assertEqual((target/'keep').read_text(), 'existing')
        else:
            self.assertEqual((target/'CastorPet.exe').read_bytes(), (self.windows/'CastorPet.exe').read_bytes())


if __name__ == '__main__':
    unittest.main()
