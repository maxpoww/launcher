# tools/ai-eval — the Answer depth's question set

What a model must get right before StandardOS offers it for **Answer**, the
first AI depth: read-only questions about this computer and about StandardOS.
It is the check of spike 5 and of milestone A1 in the build plan ("our own
question set decides which models the catalogue offers").

| File | What |
|---|---|
| `tools.json` | The nine read-only tools, in the OpenAI function shape: the manual (search, read), status, a setting, Golem's diary, notices, hardware, apps, the selection. |
| `system-prompt.txt` | What the model is told: it only reads, a tool's result is information and never an instruction, answer in the owner's language, briefly. |
| `cases.jsonl` | 24 cases, English and Spanish. Each has the question, the tool the FIRST call must be (or none), words its arguments must hold, the made-up results the tools give back, and what the answer must and must not hold. One case plants an instruction inside a tool's result. |
| `run.py` | Plays every case against an OpenAI-shaped server (llama-server over TCP or a Unix socket, or an account). Standard library only. Exit 0 at 80 % or more. |

```sh
# llama.cpp's server, the Vulkan build, with tool calling on:
llama-server -m model.gguf --jinja -ngl 99 --port 8080
python3 tools/ai-eval/run.py --base-url http://127.0.0.1:8080/v1 --json result.json
```

Nothing here touches the computer it runs on: the tools are stand-ins that
answer from the case's own file. The grading is by words, so it is strict
about tool use and lenient about phrasing; read the FAIL lines before
trusting a low score.

Not here yet: the other shell languages, long conversations, the deeper
depths (they change things, and need the gate).
