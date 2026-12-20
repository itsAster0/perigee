"""Asks the language server what an author sees while typing.

Run it with `mise run check-completions`.
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SETTINGS = {
    "platform": {"type": "standard"},
    "sourcemap": {"enabled": False},
    "completion": {"enabled": True},
}

# Where the cursor is (`|`), what must be offered and what must not.
CASES = [
    ("return ui.|", ["View", "Text", "Button", "Scroll", "signal", "Show", "accent", "md"], []),
    ("return ui.Button({ | })", ["label", "on_press", "variant", "a11y"], ["gap", "text"]),
    ('return ui.Button({ label = "Add", | })', ["on_press"], ["label"]),
    ("return ui.Text({ | })", ["text", "max_lines"], ["on_press"]),
    ("return ui.View({ style = { | } })", ["padding", "background", "gap"], ["label"]),
    ('return ui.Text({ text = "a", role = "|" })', ["body", "title"], ["filled"]),
]


class Server:
    def __init__(self):
        command = ["luau-lsp", "lsp"]
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
        )
        self.last_id = 0

    def send(self, message):
        body = json.dumps({"jsonrpc": "2.0", **message}).encode()
        self.process.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        self.process.stdin.flush()

    def receive(self):
        length = 0
        while (line := self.process.stdout.readline().strip()) or not length:
            if not line:
                raise SystemExit("luau-lsp stopped")
            name, value = line.split(b":")
            if name.lower() == b"content-length":
                length = int(value)
        return json.loads(self.process.stdout.read(length))

    def request(self, method, params):
        self.last_id += 1
        self.send({"id": self.last_id, "method": method, "params": params})
        while True:
            message = self.receive()
            if "method" in message and "id" in message:
                # The server asks for its settings before it answers.
                items = message.get("params", {}).get("items", [])
                self.send({"id": message["id"], "result": [SETTINGS for _ in items]})
            elif message.get("id") == self.last_id:
                if "error" in message:
                    raise SystemExit(f"{method}: {message['error']}")
                return message["result"]


def main(root, folder, module, cases):
    server = Server()
    server.request(
        "initialize",
        {
            "processId": None,
            "rootUri": root.as_uri(),
            "workspaceFolders": [{"uri": root.as_uri(), "name": "luau-tools"}],
            "capabilities": {"workspace": {"configuration": True}},
            "initializationOptions": {},
        },
    )
    server.send({"method": "initialized", "params": {}})
    failed = False
    for number, (source, wanted, unwanted) in enumerate(cases):
        uri = (root / folder / f"probe{number}.luau").as_uri()
        line = len(source[: source.index("|")])
        text = f'local ui = require("{module}")\n' + source.replace("|", "")
        document = {"uri": uri, "languageId": "luau", "version": 1, "text": text}
        server.send({"method": "textDocument/didOpen", "params": {"textDocument": document}})
        result = server.request(
            "textDocument/completion",
            {"textDocument": {"uri": uri}, "position": {"line": 1, "character": line}},
        )
        items = result["items"] if isinstance(result, dict) else result or []
        offered = {item["label"].strip('"') for item in items}
        missing = [name for name in wanted if name not in offered]
        extra = [name for name in unwanted if name in offered]
        if missing or extra:
            failed = True
            print(f"FAIL {source}\n  missing {missing}, unexpected {extra}")
            print(f"  offered {sorted(offered)[:40]}")
        else:
            print(f"PASS {source}")
    server.request("shutdown", None)
    server.send({"method": "exit"})
    return failed


failed = main(ROOT, "valid", "@perigee/std", CASES)
failed |= main(ROOT.parent / "extension-host", "lua", "@example/chips", [
    ("return ui.Chip({ | })", ["icon", "label", "on_press"], ["variant"]),
    ('return ui.Chip({ label = "Go", icon = "|" })', ["add", "check"], ["filled"]),
])
sys.exit(failed)
