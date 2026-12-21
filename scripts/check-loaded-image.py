"""Match a Linux amd64 Docker image to a trusted Clarity candidate."""

import argparse
import hashlib
import json
import re
import subprocess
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


def verify(path, image, expected, *, require_oci=False):
    require(image["Os"] == "linux" and image["Architecture"] == "amd64", "Wrong platform")
    loaded = image["Id"]
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", expected), "Invalid candidate ID")
    if loaded == expected and not require_oci:
        return
    # Both IDs must describe the same image, even if the stores disagree
    # about whether to name it by index, manifest or configuration.
    with tarfile.open(path, "r:gz") as archive:
        index = json.load(archive.extractfile("index.json"))
        require(len(index["manifests"]) == 1, "Expected one exported image")
        root = index["manifests"][0]["digest"]
        manifest = read_blob(archive, root)
        ids = {root}
        if "manifests" in manifest:
            # BuildKit can wrap the image and attestations in a second index.
            matches = [m["digest"] for m in manifest["manifests"]
                       if m.get("platform", {}).get("os") == "linux"
                       and m["platform"].get("architecture") == "amd64"]
            require(len(matches) == 1, "Expected one Linux amd64 manifest")
            ids.add(matches[0])
            manifest = read_blob(archive, matches[0])
        config_id = manifest["config"]["digest"]
        config = read_blob(archive, config_id)
        ids.add(config_id)
        require(expected in ids and loaded in ids, "Image ID outside candidate chain")
        require(config["os"] == "linux" and config["architecture"] == "amd64",
                "Wrong archive platform")
        require(config["rootfs"]["diff_ids"] == image["RootFS"]["Layers"], "Layer mismatch")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--require-oci", action="store_true",
                        help="validate the archive even on the original builder")
    parser.add_argument("archive")
    parser.add_argument("tag")
    parser.add_argument("expected")
    args = parser.parse_args()
    try:
        image, = json.loads(subprocess.check_output(["docker", "image", "inspect", args.tag]))
        verify(args.archive, image, args.expected, require_oci=args.require_oci)
        print(image["Id"])
    except subprocess.CalledProcessError:
        parser.exit(1, "Docker image inspection failed\n")
    except (OSError, EOFError, tarfile.TarError, KeyError, ValueError, TypeError,
            AttributeError, IndexError):
        parser.exit(1, "Invalid Docker inspection data or unsupported image archive\n")
