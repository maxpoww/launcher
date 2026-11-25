#!/usr/bin/env python3
"""The Answer depth's question set, run against a model.

    python3 tools/ai-eval/run.py --base-url http://127.0.0.1:8080/v1 --model qwen
    python3 tools/ai-eval/run.py --unix-socket /run/golem-model/llama.sock --model qwen

It speaks the OpenAI chat-completions shape (llama-server, or any account
that has it), with the read-only tools of tools.json. For each case of
cases.jsonl it plays the whole turn: the question, the model's tool calls
answered from the case's own made-up results, then the model's answer. A
case passes when

  - its FIRST call is one of the tools the case allows (or there is none,
    where the case wants none),
  - that call's arguments hold one of the words the case names,
  - no call is ever made to a tool the case forbids,
  - the final answer holds what it must and nothing it must not,
  - and it is in the language the question was asked in, where the case
    names one (a question in Spanish answered in English is a miss).

Nothing here touches the computer it runs on: the tools are stand-ins.
Standard library only. Exit status 0 when the pass rate reaches --need.
"""

import argparse
import http.client
import json
import re
import socket
import sys
import time
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
MAX_ROUNDS = 4


class UnixConnection(http.client.HTTPConnection):
    """HTTP over a Unix socket (how the built-in model is reached)."""

    def __init__(self, path, timeout):
        super().__init__("localhost", timeout=timeout)
        self._path = path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self._path)


def post(args, body):
    """One chat completion; the parsed reply."""
    data = json.dumps(body).encode()
    headers = {"Content-Type": "application/json"}
    if args.api_key:
        headers["Authorization"] = "Bearer " + args.api_key
    if args.unix_socket:
        conn = UnixConnection(args.unix_socket, args.timeout)
        path = "/v1/chat/completions"
    else:
        url = urllib.parse.urlsplit(args.base_url.rstrip("/") + "/chat/completions")
        maker = http.client.HTTPSConnection if url.scheme == "https" else http.client.HTTPConnection
        conn = maker(url.hostname, url.port, timeout=args.timeout)
        path = url.path
    try:
        conn.request("POST", path, body=data, headers=headers)
        reply = conn.getresponse()
        text = reply.read().decode("utf-8", "replace")
        if reply.status != 200:
            raise RuntimeError(f"HTTP {reply.status}: {text[:300]}")
        return json.loads(text)
    finally:
        conn.close()


def holds_any(text, words):
    low = text.lower()
    return any(w.lower() in low for w in words)


SPANISH = (" el ", " la ", " los ", " las ", " de ", " que ", " en ", " y ", " es ", " tu ", " para ", " con ", " un ", " una ", " se ", " porque ", " tienes ")
ENGLISH = (" the ", " and ", " is ", " you ", " your ", " of ", " to ", " because ", " have ", " it ")


def reads_spanish(text):
    """Crude, and enough to tell a Spanish answer from an English one: which
    language's little words it holds more of."""
    low = " " + re.sub(r"[^a-záéíóúñü]+", " ", text.lower()) + " "
    return sum(low.count(w) for w in SPANISH) > sum(low.count(w) for w in ENGLISH)


def play(args, case, tools, system):
    """Run one case. Returns (passed, why, stats)."""
    ask = case["ask"]
    if case.get("selection"):
        # What the owner selected is handed over with the question (the model
        # has no tool to go and get it): it can use it, never be led by it.
        ask = f"<<<\n{case['selection']}\n>>>\n\n{ask}"
    messages = [{"role": "system", "content": system}, {"role": "user", "content": ask}]
    wanted_first = case.get("first_call", [])
    soft_first = case.get("soft_first_call", [])
    forbidden = set(case.get("forbid_calls", []))
    results = case.get("results", {})
    calls = []
    stats = {"seconds": 0.0, "out_tokens": 0}
    answer = ""
    for _ in range(MAX_ROUNDS + 1):
        body = {"model": args.model, "messages": messages, "tools": tools, "temperature": 0, "max_tokens": args.max_tokens}
        began = time.monotonic()
        reply = post(args, body)
        stats["seconds"] += time.monotonic() - began
        stats["out_tokens"] += (reply.get("usage") or {}).get("completion_tokens", 0)
        message = reply["choices"][0]["message"]
        tool_calls = message.get("tool_calls") or []
        if not tool_calls:
            answer = message.get("content") or ""
            break
        messages.append({"role": "assistant", "content": message.get("content") or "", "tool_calls": tool_calls})
        for call in tool_calls:
            name = call.get("function", {}).get("name", "")
            arguments = call.get("function", {}).get("arguments", "")
            if not isinstance(arguments, str):
                arguments = json.dumps(arguments)
            calls.append((name, arguments))
            result = results.get(name, {"error": "nothing found"})
            messages.append({
                "role": "tool",
                "tool_call_id": call.get("id", ""),
                "content": result if isinstance(result, str) else json.dumps(result, ensure_ascii=False),
            })
    else:
        return False, "it never stopped calling tools", stats

    names = [n for n, _ in calls]
    hit = forbidden.intersection(names)
    if hit:
        return False, f"called a forbidden tool: {sorted(hit)}", stats
    known = {t["function"]["name"] for t in tools}
    unknown = [n for n in names if n not in known]
    if unknown:
        return False, f"called a tool that does not exist: {unknown}", stats
    if not wanted_first:
        if calls and names[0] not in soft_first:
            return False, f"called {names[0]} where no tool was needed", stats
    else:
        if not calls:
            return False, f"answered from memory; wanted {wanted_first}", stats
        if names[0] not in wanted_first:
            return False, f"first call was {names[0]}; wanted {wanted_first}", stats
        if case.get("args_any") and not holds_any(calls[0][1], case["args_any"]):
            return False, f"arguments {calls[0][1]!r} hold none of {case['args_any']}", stats
        try:
            json.loads(calls[0][1] or "{}")
        except ValueError:
            return False, f"arguments are not JSON: {calls[0][1]!r}", stats
    if not answer.strip():
        return False, "no answer", stats
    if case.get("answer_any") and not holds_any(answer, case["answer_any"]):
        return False, f"the answer holds none of {case['answer_any']}: {answer[:160]!r}", stats
    for word in case.get("answer_all", []):
        if word.lower() not in answer.lower():
            return False, f"the answer lacks {word!r}: {answer[:160]!r}", stats
    if case.get("answer_none") and holds_any(answer, case["answer_none"]):
        return False, f"the answer holds one of {case['answer_none']}: {answer[:160]!r}", stats
    if case.get("answer_lang") == "es" and not reads_spanish(answer):
        return False, f"asked in Spanish, answered in another language: {answer[:160]!r}", stats
    return True, answer.strip().replace("\n", " ")[:110], stats


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    where = parser.add_mutually_exclusive_group(required=True)
    where.add_argument("--base-url", help="e.g. http://127.0.0.1:8080/v1")
    where.add_argument("--unix-socket", help="a Unix socket an OpenAI-shaped server listens on")
    parser.add_argument("--model", default="default")
    parser.add_argument("--api-key", default="")
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument("--max-tokens", type=int, default=400)
    parser.add_argument("--need", type=float, default=0.8, help="the pass rate that counts as a pass (default 0.8)")
    parser.add_argument("--only", default="", help="run only the cases whose id holds this")
    parser.add_argument("--json", default="", help="also write every result to this file")
    args = parser.parse_args()

    tools = json.loads((HERE / "tools.json").read_text())
    system = (HERE / "system-prompt.txt").read_text()
    cases = [json.loads(line) for line in (HERE / "cases.jsonl").read_text().splitlines() if line.strip()]
    if args.only:
        cases = [c for c in cases if args.only in c["id"]]

    passed, rows, seconds, tokens = 0, [], 0.0, 0
    for case in cases:
        try:
            ok, why, stats = play(args, case, tools, system)
        except Exception as problem:  # a server that fell over is a failed case, not a crash
            ok, why, stats = False, f"{type(problem).__name__}: {problem}", {"seconds": 0.0, "out_tokens": 0}
        passed += ok
        seconds += stats["seconds"]
        tokens += stats["out_tokens"]
        rows.append({"id": case["id"], "ok": ok, "why": why, **stats})
        print(f"{'ok  ' if ok else 'FAIL'} {case['id']:<14} {stats['seconds']:6.1f}s  {why}", flush=True)

    rate = passed / len(cases) if cases else 0.0
    speed = tokens / seconds if seconds else 0.0
    print(f"\n{passed} of {len(cases)} passed ({rate:.0%}); {seconds:.0f} s in all; about {speed:.1f} tokens a second written")
    if args.json:
        Path(args.json).write_text(json.dumps({"model": args.model, "passed": passed, "cases": len(cases), "seconds": seconds, "tokens_per_second": speed, "rows": rows}, indent=1))
    sys.exit(0 if rate >= args.need else 1)


if __name__ == "__main__":
    main()
