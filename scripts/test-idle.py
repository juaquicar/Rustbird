"""Start the real desktop in the private session created by test-keyring.sh."""
import os
from pathlib import Path
import socketserver
import sqlite3
import ssl
import subprocess
import sys
import threading
import time

assert os.environ["RUSTBIRD_TEST_VAULT"] == "isolated"
tmp = Path(os.environ["HOME"])
cert = tmp / "local.pem"
key = tmp / "local.key"
subprocess.run(["openssl", "req", "-x509", "-newkey", "ec",
                "-pkeyopt", "ec_paramgen_curve:prime256v1", "-noenc",
                "-subj", "/CN=loopback", "-days", "1",
                "-addext", "subjectAltName=IP:127.0.0.1",
                "-addext", "basicConstraints=critical,CA:FALSE",
                "-keyout", key, "-out", cert], check=True, stderr=subprocess.PIPE)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
trigger = threading.Event()
stored = {name: threading.Event() for name in ("test", "second")}
connected = set()
simultaneous = threading.Barrier(2, timeout=5)
downloading = threading.Barrier(2, timeout=5)
shutdown = threading.Event()


class LocalMailbox(socketserver.StreamRequestHandler):
    def handle(self):
        def send(s):
            self.wfile.write((s + "\r\n").encode())
        send("* OK IMAP4rev1")
        while line := self.rfile.readline():
            tag, cmd = line.decode().strip().split(" ", 1)
            if cmd == "CAPABILITY":
                send("* CAPABILITY IMAP4rev1 IDLE")
            elif cmd.startswith("LOGIN "):
                alias = cmd.split('"')[1].split("@")[0]
                connected.add(alias)
                password = "only-for-local-tests" if alias == "test" else f"local-{alias}"
                assert alias in stored
                assert cmd == f'LOGIN "{alias}@example.org" "{password}"'
            elif cmd in ("EXAMINE INBOX", "SELECT INBOX"):
                send("* 1 EXISTS")
                send("* OK [UIDVALIDITY 13] mailbox")
                if cmd.startswith("SELECT"):
                    send(f"{tag} OK [READ-WRITE]")
                    continue
            elif cmd == "IDLE":
                simultaneous.wait()
                send("+ ready")
                if trigger.wait(timeout=10):
                    send("* 1 FETCH (FLAGS (\\Seen))")
                shutdown.wait(timeout=10)
                return
            elif cmd.startswith("UID SEARCH "):
                send("* SEARCH 1")
            elif cmd.startswith("UID FETCH 1 "):
                if "BODY.PEEK" in cmd:
                    downloading.wait()
                    body = f"From: {alias}@example.org\r\nSubject: TLS {alias}\r\n\r\nHello"
                    send(f"* 1 FETCH (UID 1 FLAGS () BODY[] {{{len(body)}}}\r\n{body})")
                else:
                    flags = "\\Seen" if trigger.is_set() else ""
                    if stored[alias].is_set():
                        flags += " \\Flagged"
                    send(f"* 1 FETCH (UID 1 FLAGS ({flags}))")
            elif cmd == "UID STORE 1 +FLAGS.SILENT (\\Flagged)":
                assert trigger.is_set()
                stored[alias].set()
            elif cmd == "LOGOUT":
                return
            else:
                raise AssertionError(cmd.split(" ")[0])
            send(f"{tag} OK")


def wait_for(predicate):
    for _ in range(120):
        if client.poll() is not None:
            raise RuntimeError("Rustbird exited unexpectedly")
        if predicate():
            return
        time.sleep(0.05)
    raise RuntimeError("Timed out waiting for desktop sync")


with socketserver.ThreadingTCPServer(("127.0.0.1", 0), LocalMailbox) as server:
    server.daemon_threads = True
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = dict(os.environ, SSL_CERT_FILE=str(cert), QT_QPA_PLATFORM="offscreen",
               RUSTBIRD_IDLE_TEST_PORT=str(server.server_address[1]))
    subprocess.run([sys.argv[1], "--ignored", "--exact",
                    "desktop::session::tests::seed_private_desktop"], env=env, check=True)
    path = Path(env["XDG_DATA_HOME"]) / "rustbird" / "mail.sqlite3"
    assert path.is_file()
    dbs = {"test": sqlite3.connect(path, isolation_level=None),
           "second": sqlite3.connect(path.parent / "account-1.sqlite3", isolation_level=None)}
    client = subprocess.Popen([sys.argv[2]], env=env)
    try:
        for name, db in dbs.items():
            wait_for(lambda: db.execute("SELECT COUNT(*) FROM mail").fetchone() == (1,))
            wait_for(lambda: db.execute("SELECT COUNT(*) FROM imap_baselines").fetchone() == (1,))
            assert db.execute("SELECT subject,seen,star FROM mail").fetchall() == [(f"TLS {name}", 0, 0)]
            db.execute("UPDATE mail SET star=1")
        trigger.set()
        for name, db in dbs.items():
            wait_for(lambda: stored[name].is_set() and db.execute(
                "SELECT seen,star FROM mail").fetchall() == [(1, 1)])
        assert connected == {"test", "second"}
        with sqlite3.connect(path.parent / "account-2.sqlite3") as paused:
            assert paused.execute("SELECT COUNT(*) FROM mail").fetchone() == (0,)
        print("Two concurrent TLS sessions, IDLE connections, downloads and flag merges verified. Third account stayed offline.")
    finally:
        shutdown.set()
        client.terminate()
        client.wait(timeout=3)
        for db in dbs.values():
            db.close()
        server.shutdown()
