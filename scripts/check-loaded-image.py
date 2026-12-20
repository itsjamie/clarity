"""Check a loaded Linux amd64 image after release.sh verifies the signed bundle."""

import hashlib
import json
import re
import subprocess
import sys
import tarfile


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_blob(archive, digest):
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", digest), "Invalid blob digest")
    path = "blobs/" + digest.replace(":", "/")
    data = archive.extractfile(path).read()
    require("sha256:" + hashlib.sha256(data).hexdigest() == digest, "Blob mismatch")
    return json.loads(data)


def verify(path, tag, expected):
    image, = json.loads(subprocess.check_output(["docker", "image", "inspect", tag]))
    require(image["Os"] == "linux" and image["Architecture"] == "amd64", "Wrong platform")
    loaded = image["Id"]
    if loaded == expected:
        return
    # The candidate builder can report the config digest while a containerd
    # store reports the digest of the enclosing OCI manifest.
    with tarfile.open(path, "r:gz") as archive:
        index = json.load(archive.extractfile("index.json"))
        require(any(m["digest"] == loaded for m in index["manifests"]), "Unknown manifest")
        manifest = read_blob(archive, loaded)
        require(manifest["config"]["digest"] == expected, "Wrong configuration")
        config = read_blob(archive, expected)
        require(config["rootfs"]["diff_ids"] == image["RootFS"]["Layers"], "Layer mismatch")
        print(f"Verified manifest {loaded} against configuration {expected}")


if __name__ == "__main__":
    verify(*sys.argv[1:])
