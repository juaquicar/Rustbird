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
synced = {name: threading.Event() for name in stored}
connected = set()
commands = []
simultaneous = threading.Barrier(2, timeout=5)
downloading = threading.Barrier(2, timeout=5)
shutdown = threading.Event()


class LocalMailbox(socketserver.StreamRequestHandler):
    def handle(self):
        def send(s):
            self.wfile.write((s + "\r\n").encode())
        send("* OK IMAP4rev1")
        nested = False
        read_write = False
        while line := self.rfile.readline():
            tag, cmd = line.decode().strip().split(" ", 1)
            commands.append(" ".join(cmd.split()[:2]) if cmd.startswith("UID ") else cmd.split()[0])
            if cmd == "CAPABILITY":
                send("* CAPABILITY IMAP4rev1 IDLE")
            elif cmd.startswith("LOGIN "):
                alias = cmd.split('"')[1].split("@")[0]
                connected.add(alias)
                password = "only-for-local-tests" if alias == "test" else f"local-{alias}"
                assert alias in stored
                assert cmd == f'LOGIN "{alias}@example.org" "{password}"'
            elif cmd == 'LIST "" "*"':
                send(r'* LIST (\HasNoChildren) "." "INBOX"')
                send(r'* LIST (\Noselect) "." "Proyectos"')
                send(r'* LIST (\HasNoChildren) "." "Proyectos.2026"')
                send('* LIST () "." "Enviados"')
                send('* LIST () "." "Dise&APE-o"')
            elif cmd == 'EXAMINE "Proyectos.2026"':
                nested = True
                send("* 1 EXISTS")
                send("* OK [UIDVALIDITY 13] mailbox")
            elif cmd in ("EXAMINE INBOX", "SELECT INBOX"):
                send("* 1 EXISTS")
                send("* OK [UIDVALIDITY 13] mailbox")
                if cmd.startswith("SELECT"):
                    read_write = True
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
                    if not nested:
                        downloading.wait()
                    subject = "Proyecto" if nested else f"TLS {alias}"
                    body = f"From: {alias}@example.org\r\nSubject: {subject}\r\n\r\nHello"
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
                if read_write:
                    synced[alias].set()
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
    # Opening an existing account in manual mode must list remote folders
    # without fetching any messages or connecting to dormant accounts.
    for db in dbs.values():
        db.execute("UPDATE settings SET value='0' WHERE key IN ('idle','parallel')")
    client = subprocess.Popen([sys.argv[2]], env=env)
    try:
        db = dbs["test"]
        wait_for(lambda: db.execute("SELECT COUNT(*) FROM local_folders WHERE key LIKE 'local-imap-%'").fetchone() == (3,))
        names = db.execute("SELECT name FROM local_folders ORDER BY name").fetchall()
        assert names == [("IMAP/Diseño",), ("IMAP/Enviados",), ("IMAP/Proyectos/2026",)]
        assert connected == {"test"} and commands.count("LIST") == 1
        assert set(commands) <= {"CAPABILITY", "LOGIN", "LIST", "LOGOUT"}
        assert db.execute("SELECT COUNT(*) FROM mail").fetchone() == (0,)
        print("Manual IMAP account listed folders at startup, including nested and UTF-7 names, without fetching mail.")
    finally:
        client.terminate()
        client.wait(timeout=3)
    # Explicitly open a nested folder, even with bidirectional flags
    # enabled. It must use EXAMINE, not SELECT or STORE.
    commands.clear()
    folder = db.execute("SELECT key FROM imap_folders WHERE wire='Proyectos.2026'").fetchone()[0]
    db.execute("INSERT OR REPLACE INTO settings VALUES ('startup_folder',?)", (folder,))
    client = subprocess.Popen([sys.argv[2]], env=env)
    try:
        wait_for(lambda: db.execute("SELECT subject,folder FROM mail").fetchall() == [("Proyecto", folder)])
        assert connected == {"test"} and commands.count("EXAMINE") == 1
        assert set(commands) <= {"CAPABILITY", "LOGIN", "EXAMINE", "UID SEARCH", "UID FETCH", "LOGOUT"}
        print("First open fetched only the selected remote folder in read-only mode.")
    finally:
        client.terminate()
        client.wait(timeout=3)
    db.execute("DELETE FROM settings WHERE key='startup_folder'")
    for db in dbs.values():
        db.execute("UPDATE settings SET value='1' WHERE key IN ('idle','parallel')")
    connected.clear()
    client = subprocess.Popen([sys.argv[2]], env=env)
    try:
        # A committed baseline precedes the final flags check. Let both
        # sessions finish that check before simulating a local edit.
        wait_for(lambda: all(done.is_set() for done in synced.values()))
        for name, db in dbs.items():
            wait_for(lambda: db.execute("SELECT COUNT(*) FROM mail WHERE folder='inbox'").fetchone() == (1,))
            wait_for(lambda: db.execute(
                "SELECT COUNT(*) FROM imap_baselines JOIN mail USING(id) WHERE folder='inbox'"
            ).fetchone() == (1,))
            assert db.execute("SELECT subject,seen,star FROM mail WHERE folder='inbox'").fetchall() == [(f"TLS {name}", 0, 0)]
            db.execute("UPDATE mail SET star=1 WHERE folder='inbox'")
        trigger.set()
        for name, db in dbs.items():
            wait_for(lambda: stored[name].is_set() and db.execute(
                "SELECT seen,star FROM mail WHERE folder='inbox'").fetchall() == [(1, 1)])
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
