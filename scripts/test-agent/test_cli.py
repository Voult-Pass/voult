#!/usr/bin/env python3
"""The `voult` command and its MCP server against a fake daemon.

Build first: cargo build -p voult-agent  (a debug build: the test shortens the
50 s limit with VOULT_AGENT_LIMIT_MS, which release builds ignore).

Run: python3 scripts/test-agent/test_cli.py [path/to/voult]
"""

import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VOULT = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "target/debug/voult")

TEXT = {
    "asking": "Waiting for the user. Call `voult_status` with `wait`.",
    "person_needed": "The user has to finish in the Voult window in Chrome.",
    "signed_in": "Signed in. Reload your page.",
    "no_form": "There is no sign-in form at that address. You may be signed in already.",
    "not_signed_in": "Not signed in. Ask the user what to do; do not try again by yourself.",
    "no_browser": "Chrome is not running, or the Voult extension is not connected.",
    "controlled": "This browser is controlled as a whole. "
    "Connect through a browser extension instead.",
}
FINAL = ["signed_in", "no_form", "not_signed_in", "no_browser", "controlled"]
NOT_RUNNING = "Voult is not running. Ask the user to open Voult."


class Daemon:
    """Speaks agent.sock. `states` are what one sign-in goes through: the first
    answers SignIn, each waiting Status moves one on; the last one stays, and a
    wait for it to change is left unanswered."""

    def __init__(self, path):
        self.lock = threading.Lock()
        self.reset([])
        path.parent.mkdir(mode=0o700)
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(str(path))
        self.server.listen(32)
        threading.Thread(target=self.accept, daemon=True).start()

    def reset(self, states, vault="unlocked", error=None, protocol=1, step=0.0):
        with self.lock:
            self.states, self.at = list(states), 0
            self.vault, self.error, self.protocol = vault, error, protocol
            self.step = step
            self.requests, self.hellos = [], []

    def accept(self):
        while True:
            conn, _ = self.server.accept()
            threading.Thread(target=self.serve, args=(conn,), daemon=True).start()

    @staticmethod
    def read(conn):
        def exactly(n):
            data = b""
            while len(data) < n:
                more = conn.recv(n - len(data))
                if not more:
                    raise EOFError
                data += more
            return data

        (length,) = struct.unpack("<I", exactly(4))
        assert length <= 8 * 1024, length
        return json.loads(exactly(length))

    @staticmethod
    def write(conn, message):
        body = json.dumps(message).encode()
        conn.sendall(struct.pack("<I", len(body)) + body)

    def status(self):
        state = self.states[self.at] if self.states else None
        return {"is": "status", "vault": self.vault, "sign_in": state}

    def serve(self, conn):
        try:
            with conn:
                hello = self.read(conn)
                self.hellos.append(hello)
                self.write(conn, {"protocol": self.protocol, "version": "0"})
                while True:
                    message = self.read(conn)
                    request = message["body"]
                    self.requests.append(request)
                    if self.error:
                        result = {"Err": {"code": "forbidden", "message": self.error}}
                    elif request["do"] == "lock":
                        result = {"Ok": {"is": "done"}}
                    else:
                        if request["do"] == "status" and request.get("after"):
                            time.sleep(self.step)
                            with self.lock:
                                moved = self.status()["sign_in"] != request["after"]
                                if not moved and self.at + 1 < len(self.states):
                                    self.at += 1
                                    moved = True
                            if not moved:
                                continue  # nothing new: the client gives up
                        result = {"Ok": self.status()}
                    self.write(conn, {"reply": {"id": message["id"], "result": result}})
        except (EOFError, OSError):
            pass


def run(env, *args):
    started = time.monotonic()
    done = subprocess.run(
        [VOULT, *args], env=env, capture_output=True, text=True, timeout=20
    )
    return done.returncode, done.stdout.strip(), done.stderr.strip(), time.monotonic() - started


class Mcp:
    def __init__(self, env):
        self.process = subprocess.Popen(
            [VOULT, "mcp"],
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

    def raw(self, data):
        self.process.stdin.write(data)
        self.process.stdin.flush()

    def send(self, message):
        self.raw(json.dumps({"jsonrpc": "2.0", **message}).encode() + b"\n")

    def receive(self):
        line = self.process.stdout.readline()
        assert line.endswith(b"\n"), line
        message = json.loads(line)
        assert message["jsonrpc"] == "2.0"
        return message

    def ask(self, message):
        self.send(message)
        answer = self.receive()
        assert answer["id"] == message["id"], answer
        return answer

    def close(self):
        out, err = self.process.communicate(timeout=10)
        assert self.process.returncode == 0, self.process.returncode
        assert not err, err
        return out


def modern(id, method, params=None, client="test-agent"):
    meta = {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": client, "version": "1"},
    }
    return {"id": id, "method": method, "params": {**(params or {}), "_meta": meta}}


def call(name, arguments):
    return {"name": name, "arguments": arguments}


def text_of(answer):
    result = answer["result"]
    assert [c["type"] for c in result["content"]] == ["text"], result
    return result["content"][0]["text"], result["isError"]


def test_usage(env, daemon):
    for args in [
        [],
        ["login"],
        ["login", "a", "b"],
        ["login", "https://a.example", "--reason"],
        ["login", "https://a.example", "--force"],
        ["lock", "--now"],
        ["status", "--json"],
        ["mcp", "--http"],
        ["unlock"],
    ]:
        daemon.reset(["asking"])
        code, out, err, _ = run(env, *args)
        assert (code, out) == (2, "") and err.startswith("Usage:"), (args, code, out, err)
        assert not daemon.hellos, args
    code, out, _, _ = run(env, "--help")
    assert code == 0 and out.startswith("Usage:")
    code, out, _, _ = run(env, "--version")
    assert code == 0 and out.startswith("voult ")


def test_login(env, daemon):
    for state in FINAL:
        daemon.reset(["asking", state])
        code, out, err, _ = run(env, "login", "https://a.example/login", "--reason", "list books")
        assert (code, out, err) == (0 if state == "signed_in" else 1, TEXT[state], ""), (state, code, out, err)
        assert daemon.hellos == [{"protocol": 1, "role": "agent"}]
        assert daemon.requests == [
            {"do": "sign_in", "url": "https://a.example/login", "reason": "list books", "name": None},
            {"do": "status", "after": "asking"},
        ], daemon.requests
        daemon.reset([state])
        code, out, _, _ = run(env, "login", "https://a.example")
        assert out == TEXT[state] and len(daemon.requests) == 1
    # Returns as soon as the user is needed.
    daemon.reset(["asking", "person_needed", "signed_in"])
    code, out, _, _ = run(env, "login", "https://a.example")
    assert (code, out) == (3, TEXT["person_needed"]), (code, out)


def test_timeouts(env, daemon):
    quick = {**env, "VOULT_AGENT_LIMIT_MS": "600"}
    for state in ["asking"]:
        daemon.reset([state])
        code, out, err, took = run(quick, "login", "https://a.example")
        assert (code, out) == (3, TEXT[state]), (code, out, err)
        assert 0.5 < took < 3, took
    # The limit counts from the start, not from each wait.
    daemon.reset(["asking"] * 20, step=0.2)
    code, out, _, took = run(quick, "login", "https://a.example")
    assert code == 3 and took < 2, (code, out, took)


def test_status_and_lock(env, daemon):
    for vault, line in [
        ("none", "Voult has no vault yet."),
        ("locked", "Voult is locked."),
        ("unlocked", "Voult is unlocked."),
    ]:
        daemon.reset([], vault=vault)
        for args in [["status"], ["status", "--wait"]]:
            code, out, _, _ = run(env, *args)
            assert (code, out) == (0, line), (args, code, out)
    daemon.reset(["asking"])
    code, out, _, _ = run(env, "status")
    assert (code, out) == (0, f"Voult is unlocked.\nLatest sign-in: {TEXT['asking']}"), out
    assert len(daemon.requests) == 1

    quick = {**env, "VOULT_AGENT_LIMIT_MS": "600"}
    for states, code_want, last in [
        (["asking", "signed_in"], 0, "signed_in"),
        (["asking", "not_signed_in"], 1, "not_signed_in"),
        (["asking", "person_needed", "signed_in"], 3, "person_needed"),
        (["person_needed", "signed_in"], 0, "signed_in"),
        (["person_needed"], 3, "person_needed"),
        (["asking"], 3, "asking"),
    ]:
        daemon.reset(states)
        code, out, _, _ = run(quick, "status", "--wait")
        assert (code, out.splitlines()[1]) == (code_want, f"Latest sign-in: {TEXT[last]}"), (states, code, out)

    daemon.reset([])
    code, out, _, _ = run(env, "lock")
    assert (code, out) == (0, "Voult is locked.") and daemon.requests == [{"do": "lock"}]


def test_errors(env, daemon):
    message = "Agents are switched off in Voult's Settings."
    for args in [["login", "https://a.example"], ["status"], ["status", "--wait"], ["lock"]]:
        daemon.reset([], error=message)
        code, out, err, _ = run(env, *args)
        assert (code, out, err) == (1, "", message), (args, code, out, err)
    daemon.reset([], protocol=2)
    code, _, err, _ = run(env, "status")
    assert code == 1 and "different versions" in err, err
    with tempfile.TemporaryDirectory() as empty:
        # Not without it: that is the directory of whoever runs this test.
        for runtime in [empty, "relative", ""]:
            other = {k: v for k, v in env.items() if k != "XDG_RUNTIME_DIR"}
            other["XDG_RUNTIME_DIR"] = runtime
            for args in [["login", "https://a.example"], ["status"], ["lock"]]:
                code, out, err, _ = run(other, *args)
                assert (code, out, err) == (1, "", NOT_RUNNING), (runtime, args, code, err)
    # Nobody reads the output: still the right exit code, and no panic.
    daemon.reset(["signed_in"])
    read, write = os.pipe()
    os.close(read)
    done = subprocess.run([VOULT, "login", "https://a.example"], env=env, stdout=write, stderr=subprocess.PIPE, timeout=10)
    os.close(write)
    assert (done.returncode, done.stderr) == (0, b""), done


def test_mcp_modern(env, daemon):
    daemon.reset(["asking", "signed_in"])
    mcp = Mcp(env)
    result = mcp.ask(modern("d", "server/discover"))["result"]
    assert result["resultType"] == "complete" and result["supportedVersions"] == ["2026-07-28"]
    assert result["capabilities"] == {"tools": {}} and result["cacheScope"] == "public"
    assert result["ttlMs"] > 0 and "never get the password" in result["instructions"]
    assert result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "voult"

    result = mcp.ask(modern(1, "tools/list"))["result"]
    assert result["resultType"] == "complete" and result["cacheScope"] == "public"
    assert [t["name"] for t in result["tools"]] == ["voult_sign_in", "voult_status", "voult_lock"]
    for tool in result["tools"]:
        assert tool["inputSchema"]["type"] == "object" and tool["description"]

    answer = mcp.ask(modern(2, "tools/call", call("voult_sign_in", {"url": "https://a.example", "reason": "books"}), client="n" * 90))
    assert text_of(answer) == (TEXT["signed_in"], False) and answer["result"]["resultType"] == "complete"
    assert daemon.requests[0] == {"do": "sign_in", "url": "https://a.example", "reason": "books", "name": "n" * 60}

    assert text_of(mcp.ask(modern(3, "tools/call", call("voult_lock", {})))) == ("Voult is locked.", False)
    for id, params in enumerate([call("voult_sign_in", {}), call("voult_sign_in", {"url": 1}), call("voult_status", {"wait": "yes"})], 10):
        assert text_of(mcp.ask(modern(id, "tools/call", params)))[1] is True
    for id, params in enumerate([call("voult_unlock", {}), {"name": "voult_lock", "arguments": []}], 20):
        assert mcp.ask(modern(id, "tools/call", params))["error"]["code"] == -32602

    old = modern(30, "tools/list")
    old["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = "1900-01-01"
    error = mcp.ask(old)["error"]
    assert error["code"] == -32022 and error["data"] == {"supported": ["2026-07-28"], "requested": "1900-01-01"}
    bare = modern(31, "tools/list")
    del bare["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]
    assert mcp.ask(bare)["error"]["code"] == -32602

    daemon.reset([], error="Agents are switched off.")
    assert text_of(mcp.ask(modern(32, "tools/call", call("voult_status", {})))) == ("Agents are switched off.", True)
    assert not mcp.close()


def test_mcp_legacy(env, daemon):
    daemon.reset(["no_form"])
    mcp = Mcp(env)
    result = mcp.ask({"id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "old-agent", "version": "1"}}})["result"]
    assert result["protocolVersion"] == "2025-06-18" and result["serverInfo"]["name"] == "voult"
    assert result["capabilities"] == {"tools": {}} and "resultType" not in result
    mcp.send({"method": "notifications/initialized"})
    assert mcp.ask({"id": 1, "method": "ping"})["result"] == {}
    result = mcp.ask({"id": 2, "method": "tools/list"})["result"]
    assert len(result["tools"]) == 3 and set(result) == {"tools"}
    answer = mcp.ask({"id": 3, "method": "tools/call", "params": call("voult_sign_in", {"url": "https://a.example"})})
    assert text_of(answer) == (TEXT["no_form"], False) and set(answer["result"]) == {"content", "isError"}
    assert daemon.requests[0]["name"] == "old-agent"
    assert mcp.ask({"id": 4, "method": "resources/list"})["error"]["code"] == -32601
    assert not mcp.close()


def test_mcp_at_once(env, daemon):
    """A call that waits does not hold up others; a cancelled one is not answered."""
    daemon.reset(["asking"])
    mcp = Mcp({**env, "VOULT_AGENT_LIMIT_MS": "1500"})
    started = time.monotonic()
    mcp.send(modern("wait", "tools/call", call("voult_sign_in", {"url": "https://a.example"})))
    mcp.send(modern("gone", "tools/call", call("voult_status", {"wait": True})))
    mcp.send({"method": "notifications/cancelled", "params": {"requestId": "gone"}})
    assert text_of(mcp.ask(modern("quick", "tools/call", call("voult_status", {}))))[0].startswith("Voult is unlocked.")
    assert time.monotonic() - started < 1
    answer = mcp.receive()
    assert answer["id"] == "wait" and text_of(answer) == (TEXT["asking"], False), answer
    assert 1.4 < time.monotonic() - started < 4
    time.sleep(0.3)
    # Too many at once are refused rather than piled up.
    for n in range(9):
        mcp.send(modern(n, "tools/call", call("voult_status", {"wait": True})))
    first = mcp.receive()
    assert first["id"] == 8 and text_of(first)[1] is True, first
    assert sorted(mcp.receive()["id"] for _ in range(8)) == list(range(8))
    assert not mcp.close(), "the cancelled call was answered"


def test_mcp_garbage(env, daemon):
    daemon.reset([])
    mcp = Mcp(env)
    for line, code in [
        (b"{\n", -32700),
        (b"\xff\xfe\x00\n", -32700),
        (b"[" * 20000 + b"\n", -32700),
        (b"42\n", -32600),
        (b"[]\n", -32600),
        (b'{"id":1}\n', -32600),
        (b'{"jsonrpc":"2.0","id":{},"method":"ping"}\n', -32600),
        (b"x" * (64 * 1024 + 1) + b"\n", -32600),
        (b"x" * (8 * 1024 * 1024) + b"\n", -32600),
    ]:
        mcp.raw(line)
        answer = mcp.receive()
        assert answer["id"] is None and answer["error"]["code"] == code, (line[:40], answer)
    mcp.raw(b"\n\r\n")
    mcp.send({"method": "notifications/unknown"})
    mcp.send({"id": 1, "result": {}})
    assert mcp.ask({"id": 2, "method": "ping"})["result"] == {}
    mcp.raw(b'{"jsonrpc":"2.0","id":3,"method":"ping"')  # cut off at the end
    assert json.loads(mcp.close())["error"]["code"] == -32700

    # Stdin closes while a call waits: the server leaves at once.
    daemon.reset(["asking"])
    mcp = Mcp(env)
    mcp.send(modern(1, "tools/call", call("voult_sign_in", {"url": "https://a.example"})))
    time.sleep(0.3)
    assert not mcp.close()

    # Stdout is gone: it leaves quietly.
    mcp = Mcp(env)
    mcp.process.stdout.close()
    mcp.send({"id": 1, "method": "ping"})
    assert mcp.process.wait(timeout=10) == 0
    assert mcp.process.stderr.read() == b""


def main():
    with tempfile.TemporaryDirectory() as tmp:
        env = {"PATH": os.environ["PATH"], "HOME": tmp, "XDG_RUNTIME_DIR": tmp}
        daemon = Daemon(Path(tmp) / "voult/agent.sock")
        for name, test in list(globals().items()):
            if name.startswith("test_"):
                test(env, daemon)
                print(f"ok {name}")
    print("all passed")


if __name__ == "__main__":
    main()
