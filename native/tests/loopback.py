"""Run native E2EE, message actions and cold restore against a disposable Synapse.

From the repository root, with Rust and a Python 3.12 virtualenv:
    python -m pip install matrix-synapse==1.143.0 prometheus-client==0.21.1
    python native/tests/loopback.py
"""

import base64
import http.client
import json
import os
import secrets
import signal
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import closing, contextmanager
from pathlib import Path
from urllib.parse import quote, urlsplit


HOST = "127.0.0.1"
NATIVE = Path(__file__).resolve().parents[1]
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z/AfAAQAAf8iCjrwAAAAAElFTkSuQmCC"
)


def request(port, path, body=None, token=None, *, raw=False):
    # Connect directly to the bound port. Never follow redirects or a proxy.
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    data = None if body is None else json.dumps(body).encode()
    with closing(http.client.HTTPConnection(HOST, port, timeout=10)) as conn:
        conn.request("GET" if data is None else "POST", "/_matrix/client/" + path, data, headers)
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"Synapse returned HTTP {response.status} for {path}")
        return response.read() if raw else json.load(response)


@contextmanager
def synapse(work):
    with socket.socket() as listener:
        listener.bind((HOST, 0))
        port = listener.getsockname()[1]
    host = f"{HOST}:{port}"
    config = {
        "server_name": host,
        "public_baseurl": f"http://{host}/",
        "listeners": [{
            "port": port, "type": "http", "tls": False, "bind_addresses": [HOST],
            "resources": [{"names": ["client"]}],
        }],
        # Fixture creation and interactive tests exercise several rooms and
        # membership changes in a burst on this private, disposable listener.
        "rc_message": {"per_second": 10, "burst_count": 50},
        "rc_room_creation": {"per_second": 5, "burst_count": 25},
        "rc_joins": {"local": {"per_second": 5, "burst_count": 25}},
        "federation_domain_whitelist": [],
        "trusted_key_servers": [],
        "room_list_publication_rules": [{"user_id": "@alice:*", "action": "allow"}],
        "report_stats": False,
        "enable_registration": True,
        "enable_registration_without_verification": True,
        "macaroon_secret_key": secrets.token_hex(32),
        "database": {"name": "sqlite3", "args": {"database": "synapse.db"}},
    }
    (work / "homeserver.yaml").write_text(json.dumps(config))
    cmd = [sys.executable, "-B", "-m", "synapse.app.homeserver", "-c", "homeserver.yaml"]
    with subprocess.Popen(cmd, cwd=work, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL, start_new_session=True) as server:
        try:
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if server.poll() is not None:
                    raise RuntimeError("Synapse failed to start. Check the virtualenv dependencies.")
                try:
                    if request(port, "versions").get("versions"):
                        break
                except (OSError, http.client.HTTPException):
                    time.sleep(0.1)
            else:
                raise TimeoutError("Synapse did not become ready")
            yield port
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()


def prepare(work, port):
    passwords = {name: secrets.token_urlsafe(24) for name in ("alice", "bob")}
    alice, bob = [
        request(port, "v3/register", {
            "username": name, "password": password, "auth": {"type": "m.login.dummy"},
        }) for name, password in passwords.items()
    ]

    def encrypted_room(name):
        room = request(port, "v3/createRoom", {
            "name": name,
            "preset": "private_chat",
            "creation_content": {"m.federate": False},
            "invite": [bob["user_id"]],
            "initial_state": [{
                "type": "m.room.encryption", "state_key": "",
                "content": {"algorithm": "m.megolm.v1.aes-sha2"},
            }],
        }, alice["access_token"])["room_id"]
        request(port, "v3/rooms/" + quote(room, safe="") + "/join", {}, bob["access_token"])
        return room

    room = encrypted_room("Native loopback")
    safe = encrypted_room("Encrypted batch destination")
    (work / "safe.txt").write_text(safe)
    path = "v3/rooms/" + quote(room, safe="")
    members = request(port, path + "/joined_members", token=alice["access_token"])["joined"]
    if set(members) != {alice["user_id"], bob["user_id"]}:
        raise RuntimeError("Expected both disposable users in the room")
    # A separate unencrypted room exercises bridge role lookup when the initial
    # sliding-sync room row has no bridge metadata. No actual bridge is contacted.
    bridge = request(port, "v3/createRoom", {
        "name": "Role mapping",
        "preset": "private_chat",
        "creation_content": {"m.federate": False},
        "invite": [bob["user_id"]],
        "power_level_content_override": {
            "users": {alice["user_id"]: 100, bob["user_id"]: 75}
        },
        "initial_state": [{
            "type": "m.bridge", "state_key": "pylon",
            "content": {"protocol": {"displayname": "Matrix Pylon", "id": "pylon"}},
        }],
    }, alice["access_token"])["room_id"]
    request(port, "v3/rooms/" + quote(bridge, safe="") + "/join", {}, bob["access_token"])
    (work / "bridge.txt").write_text(bridge)
    # Remove the setup devices before the real clients exchange keys.
    for account in (alice, bob):
        request(port, "v3/logout", {}, account["access_token"])
    (work / "passwords.json").write_text(json.dumps(passwords))
    (work / "sample.png").write_bytes(PNG)
    return room, safe, bridge, passwords["bob"]


def verify_events(port, room, safe, bridge, password, received):
    # Independent raw reads after both native processes have exited.
    token = request(port, "v3/login", {
        "type": "m.login.password", "identifier": {"type": "m.id.user", "user": "bob"},
        "password": password,
    })["access_token"]
    host = f"{HOST}:{port}"
    for key in ("text", "image"):
        event_id = received[key]
        path = f"v3/rooms/{quote(room, safe='')}/event/{quote(event_id, safe='')}"
        event = request(port, path, token=token)
        content = event["content"]
        if (event["type"] != "m.room.encrypted" or event["event_id"] != event_id
                or event["sender"] != f"@alice:{host}"
                or content["algorithm"] != "m.megolm.v1.aes-sha2" or not content["ciphertext"]
                or {"body", "file", "url", "msgtype"}.intersection(content)):
            raise RuntimeError(f"Expected an encrypted {key} event on the server")

    def timeline(room_id):
        path = f"v3/rooms/{quote(room_id, safe='')}/messages?dir=b&limit=100"
        events = request(port, path, token=token)["chunk"]
        return [event for event in events if "state_key" not in event]

    if any(event["type"] == "m.room.message" for event in timeline(room)):
        raise RuntimeError("Plaintext message in the encrypted source room")

    # Both the declined batch (safe destination first) and stale consent must
    # send nothing. Only the final confirmed forward should reach Synapse.
    if timeline(safe):
        raise RuntimeError("A declined batch partially sent to the encrypted destination")
    messages = timeline(bridge)
    if len(messages) != 1 or messages[0]["type"] != "m.room.message":
        raise RuntimeError("Expected exactly one message in the plaintext room")
    message = messages[0]
    content = message["content"]
    if (message["sender"] != f"@bob:{host}" or content["msgtype"] != "m.text"
            or not content["body"] or room in json.dumps(content) or "m.relates_to" in content):
        raise RuntimeError("Unexpected plaintext forward of private reply")

    media = urlsplit(received["mxc"])
    if media.scheme != "mxc" or media.netloc != host or not media.path[1:].isalnum():
        raise RuntimeError("Expected local encrypted media")
    path = f"v1/media/download/{host}{media.path}"
    stored = request(port, path, token=token, raw=True)
    if len(stored) != len(PNG) or stored == PNG:
        raise RuntimeError("Unexpected encrypted image bytes on the server")


def isolated_case(phases, proof, verify_room=False):
    with tempfile.TemporaryDirectory(prefix="sable-case-") as directory:
        work = Path(directory)
        with synapse(work) as port:
            room, _, bridge, password = prepare(work, port)
            env = dict(os.environ, NO_PROXY=HOST, no_proxy=HOST, SABLE_LOOPBACK_DIR=directory,
                       SABLE_LOOPBACK_PORT=str(port), SABLE_LOOPBACK_ROOM=room)
            for phase in phases:
                subprocess.run(["cargo", "test", "--locked", "--no-default-features",
                                "--test", "loopback", "--", "--ignored", "--exact", phase],
                               cwd=NATIVE, env=env, check=True, timeout=420)
            if not (work / proof).is_file():
                raise RuntimeError("Missing result for " + phases[-1])
            if proof == "inbox-verified":
                token = request(port, "v3/login", {
                    "type": "m.login.password", "identifier": {"type": "m.id.user", "user": "alice"},
                    "password": json.loads((work / "passwords.json").read_text())["alice"],
                })["access_token"]
                public, parent, child = [quote((work / name).read_text(), safe="")
                                         for name in ("public-room", "parent-space", "subspace")]
                creation = request(port, f"v3/rooms/{public}/state/m.room.create", token=token)
                if creation.get("m.federate") is not False or creation.get("room_version") != "10":
                    raise RuntimeError("Unexpected room federation or version")
                edge = request(port, f"v3/rooms/{parent}/state/m.space.child/{child}", token=token)
                if not edge.get("via"):
                    raise RuntimeError("Missing child space")
            if verify_room:
                token = request(port, "v3/login", {
                    "type": "m.login.password", "identifier": {"type": "m.id.user", "user": "bob"},
                    "password": password,
                })["access_token"]
                result = json.loads((work / proof).read_text())
                for kind in ("text", "image"):
                    path = f"v3/rooms/{quote(bridge, safe='')}/event/{quote(result[kind], safe='')}"
                    event = request(port, path, token=token)
                    if event["type"] != "m.room.encrypted" or "body" in event["content"]:
                        raise RuntimeError("Plaintext after enabling encryption")


def test_recovery():
    isolated_case(("recover_history",), "restored-history")
    print("Verified backup recovery, selective and full key-file import on fresh devices.")


def test_verification():
    isolated_case(("verify_devices",), "verified-devices")
    print("Verified device comparison, mismatch and QR exchange.")


def test_accounts():
    isolated_case(("accounts_start", "accounts_restore"), "account-verified")
    print("Verified multi-account restore, revocation, reauthentication and removal.")


def test_room_settings():
    isolated_case(("room_settings",), "secured.json", verify_room=True)
    print("Verified room permissions, topic, name, joining rules and encryption of new messages.")


def main():
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    with tempfile.TemporaryDirectory(prefix="sable-loopback-") as directory:
        work = Path(directory)
        with synapse(work) as port:
            room, safe, bridge, password = prepare(work, port)
            env = dict(os.environ, NO_PROXY=HOST, no_proxy=HOST, SABLE_LOOPBACK_DIR=directory,
                       SABLE_LOOPBACK_PORT=str(port), SABLE_LOOPBACK_ROOM=room)
            cmd = ["cargo", "test", "--locked", "--no-default-features", "--test", "loopback",
                   "--", "--ignored", "--exact"]
            subprocess.run([*cmd, "encrypted_roundtrip"], cwd=NATIVE, env=env, check=True)
            (work / "passwords.json").unlink()
            subprocess.run([*cmd, "encrypted_restore"], cwd=NATIVE, env=env, check=True)
            received = json.loads((work / "restored.json").read_text())
            verify_events(port, room, safe, bridge, password, received)
    print("Verified encrypted text and PNG, replies, edits, reactions, redaction, "
          "guarded forwarding, cold restore and search.")
    test_accounts()
    test_recovery()
    test_verification()
    test_room_settings()
    isolated_case(("invitations_and_requests",), "inbox-verified")


if __name__ == "__main__":
    main()
