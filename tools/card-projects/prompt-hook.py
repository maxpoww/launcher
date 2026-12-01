#!/usr/bin/env python3
"""The owner's prompts onto the card's PROJECTS (launcher `card/project.rs`).

A Claude Code `UserPromptSubmit` hook: Claude Code hands it the prompt as
JSON on stdin ({"session_id", "prompt", ...}); it sends the prompt to the dock
as `waverunner-ctl card project prompt <session_id> <text>`. The dock files it
in the project that conversation was attached to, or keeps it waiting (out of
sight) until the conversation is attached.

It never prints (a UserPromptSubmit hook's output would go into the prompt),
never blocks the prompt (2 s at most, every failure ignored) and always exits
0. A bare slash command (`/clear`) is not a prompt and is left out.

Settings (~/.claude/settings.json):
  "hooks": {"UserPromptSubmit": [{"hooks": [{"type": "command",
      "command": "python3 -I ~/.claude/hooks/card-prompt-hook.py"}]}]}
The ctl: $WAVERUNNER_CTL, else `waverunner-ctl` on PATH, else the launcher's
debug and release builds.
"""

import json
import os
import shutil
import subprocess
import sys

# More than the dock keeps (4000) is never sent: the command is one line.
SEND_MAX = 6000

# What Claude Code hands this hook that the owner did not type.
NOT_THE_OWNER = ("<cross-session-message", "<task-notification", "<system-reminder")


def ctl():
    for path in (
        os.environ.get("WAVERUNNER_CTL"),
        shutil.which("waverunner-ctl"),
        os.path.expanduser("~/launcher/target/debug/waverunner-ctl"),
        os.path.expanduser("~/launcher/target/release/waverunner-ctl"),
    ):
        if path and os.access(path, os.X_OK):
            return path
    return None


def one_line(text):
    """As the dock reads it back: `\\n` a line break, `\\\\` a backslash."""
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    return text.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")


def main():
    try:
        event = json.load(sys.stdin)
    except Exception:
        return
    thread = str(event.get("session_id") or "").strip()
    prompt = str(event.get("prompt") or "").strip()
    if not thread or " " in thread or not prompt:
        return
    if prompt.startswith("/") and len(prompt.split()) == 1:
        return
    # Not the owner's words: another session's message or a background
    # task's notice arrives through the same door (found live, 01-Dec).
    if prompt.startswith(NOT_THE_OWNER):
        return
    path = ctl()
    if not path:
        return
    text = one_line(prompt[:SEND_MAX])
    try:
        subprocess.run(
            [path, "card", "project", "prompt", thread, text],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=2,
            check=False,
        )
    except Exception:
        pass


if __name__ == "__main__":
    try:
        main()
    except Exception:
        pass
    sys.exit(0)
