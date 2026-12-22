"""Exercise Docker store differences without requiring a Docker daemon."""

import hashlib
import io
import itertools
import json
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest


verify = runpy.run_path(str(Path(__file__).with_name("check-loaded-image.py")))["verify"]


class ImageCheck(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "candidate.tar.gz"
        self.layers = ["sha256:" + char * 64 for char in "ab"]
        self.other = "sha256:" + "c" * 64
        self.blobs = {}
        self.config = self.blob({"os": "linux", "architecture": "amd64",
                                 "rootfs": {"diff_ids": self.layers}})
        self.manifest = self.blob({"config": {"digest": self.config}})
        self.platform = {"digest": self.manifest,
                         "platform": {"os": "linux", "architecture": "amd64"}}

    def blob(self, obj):
        data = json.dumps(obj).encode()
        digest = hashlib.sha256(data).hexdigest()
        self.blobs["blobs/sha256/" + digest] = data
        return "sha256:" + digest

    def save(self, root):
        self.blobs["index.json"] = json.dumps({"manifests": [{"digest": root}]}).encode()
        with tarfile.open(self.path, "w:gz") as archive:
            for name, data in self.blobs.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                archive.addfile(entry, io.BytesIO(data))

    def image(self, loaded):
        return {"Id": loaded, "Os": "linux", "Architecture": "amd64",
                "RootFS": {"Layers": self.layers}}

    def test_same_store_and_platform(self):
        image = self.image(self.config)
        verify(self.path, image, self.config)
        image["Architecture"] = "arm64"
        with self.assertRaisesRegex(SystemExit, "Wrong platform"):
            verify(self.path, image, self.config)

    def scan(self):
        names = ("axum", "rusqlite", "libsqlite3-sys")
        lock = {"package": [{"name": name, "version": "1.0.0"} for name in names]}
        result = {"Target": "usr/local/bin/clarity-server", "Type": "rustbinary",
                  "Packages": [{"Name": name, "Version": "1.0.0"} for name in names]}
        return {"Metadata": {"ImageID": self.config, "DiffIDs": self.layers},
                "Results": [result]}, lock

    def test_scan_matches_configuration_even_on_manifest_store(self):
        self.save(self.manifest)
        for loaded in (self.config, self.manifest):
            verify(self.path, self.image(loaded), loaded, scan=self.scan())
        for field, value in (("ImageID", self.other), ("DiffIDs", self.layers[::-1])):
            report, lock = self.scan()
            report["Metadata"][field] = value
            with self.assertRaisesRegex(SystemExit, "Scan .* mismatch"):
                verify(self.path, self.image(self.config), self.config, scan=(report, lock))

    def test_scan_requires_locked_versions_in_the_server_binary(self):
        self.save(self.manifest)
        for index in range(3):
            report, lock = self.scan()
            packages = report["Results"][0]["Packages"]
            packages[index]["Version"] = "0.1.0"
            with self.assertRaisesRegex(SystemExit, "unexpected .* version"):
                verify(self.path, self.image(self.config), self.config, scan=(report, lock))
            packages.pop(index)
            with self.assertRaisesRegex(SystemExit, "unexpected .* version"):
                verify(self.path, self.image(self.config), self.config, scan=(report, lock))
        report, lock = self.scan()
        report["Results"][0]["Target"] = "other-binary"
        with self.assertRaisesRegex(SystemExit, "server dependency inventory"):
            verify(self.path, self.image(self.config), self.config, scan=(report, lock))

    def test_classic_and_containerd_in_both_directions(self):
        self.save(self.manifest)
        for loaded, expected in itertools.permutations([self.manifest, self.config]):
            verify(self.path, self.image(loaded), expected)

    def test_builder_checks_archive_even_when_ids_match(self):
        self.save(self.manifest)
        verify(self.path, self.image(self.config), self.config, require_oci=True)
        with self.assertRaisesRegex(SystemExit, "outside candidate chain"):
            verify(self.path, self.image(self.other), self.other, require_oci=True)

    def test_attestation_is_never_an_image_id(self):
        root = self.blob({"manifests": [self.platform, {"digest": self.other,
                          "platform": {"os": "unknown", "architecture": "unknown"}}]})
        self.save(root)
        for loaded, expected in itertools.permutations([root, self.manifest, self.config], 2):
            verify(self.path, self.image(loaded), expected)
        for loaded, expected in itertools.permutations([root, self.other]):
            with self.assertRaisesRegex(SystemExit, "outside candidate chain"):
                verify(self.path, self.image(loaded), expected)

    def test_ambiguous_index(self):
        self.save(self.blob({"manifests": [self.platform, self.platform]}))
        with self.assertRaisesRegex(SystemExit, "Expected one Linux"):
            verify(self.path, self.image(self.config), self.manifest)

    def test_ordered_layers(self):
        self.save(self.manifest)
        image = self.image(self.config)
        image["RootFS"]["Layers"] = self.layers[::-1]
        with self.assertRaisesRegex(SystemExit, "Layer mismatch"):
            verify(self.path, image, self.manifest)

    def test_corrupt_manifest_or_config(self):
        for path, original in list(self.blobs.items()):
            self.blobs[path] = original + b" "
            self.save(self.manifest)
            with self.assertRaisesRegex(SystemExit, "Blob mismatch"):
                verify(self.path, self.image(self.config), self.manifest)
            self.blobs[path] = original


if __name__ == "__main__":
    unittest.main()
