# Try a handoff on this computer

From the checkout, give Tilo some unfinished work. A goal is optional.

```sh
trial=tools/tilo-local/examples/handoff.py
printf '%s\n' 'Lee is free Thursday 13–16 UTC, Ana 15–16 UTC. We need one hour. My unfinished message reads “Could we meet at”' |
  "$trial" submit --source workshop --anchor draft --wait 120
```

You can close the terminal once you have a task ID. Without `--wait`, the command returns after the first status check. The assistant keeps working on this machine while its development daemon is running.

## Pick it up again

```sh
"$trial" recent
"$trial" recent --results-only
"$trial" status "$task"
"$trial" review "$task" 'What assumption would change the conclusion?' --wait 120
```

Set `task` to the full ID including the slash. A second opinion starts from the same selection and revision. It receives its own question and keeps a separate result. It cannot see the first answer or your other context. Both agents use the same local model here and can make the same mistake.

| State | What to do |
| --- | --- |
| `offered` | The task exists. A worker hasn't started yet. |
| `working` | The worker has the material. You can leave. |
| `needs_answer` | Read `question` and reply with `answer`. |
| `in_review` | Read `finding`. Use `continue` to revise it. |
| `stopped` | Read `stopped`. Check `needs_time`, `worked_ms` and `limit_ms` before restarting. |

Use the `generation` and `run` from the particular result or question you saw. The same command against an older version is refused.

```sh
printf '%s' 'Thursday, in UTC.' | "$trial" answer "$task" "$generation" "$run" --wait 120
printf '%s' 'Keep the time and make it more casual.' | "$trial" continue "$task" "$generation" "$run" --wait 120
```

For a lost reply, repeat the exact submission or review with `--key` followed by the original retry UUID. Reusing that key with different work fails. An interrupted worker can be replaced explicitly with `recover`. The replacement gets the same input. The earlier worker can no longer publish a result.

```sh
printf '%s' 'The worker was interrupted.' | "$trial" recover "$task" "$generation" "$run"
```

## Control how much work starts

`submit --seconds 60` gives the task a minute of working time. `--wait` only controls how long you watch. If `needs_time` is true, give that attempt more time without changing its spending limit.

```sh
printf '%s' 'Take another minute.' | "$trial" recover "$task" "$generation" "$run" --extra-seconds 60 --wait 120
```

A private assistant with connected sources can start one draft when a check finds new work backed by evidence. It pauses at its time limit, asks if a decision is essential, and returns a draft for review. Starting a draft doesn't send a message, change the original, or authorize a purchase. The setting below doesn't connect any accounts, collect files or start a schedule. A new trial has no connected sources.

```sh
"$trial" drafts
"$trial" drafts --seconds 90
"$trial" drafts --seconds 0
"$trial" stop
```

The middle two commands enable automatic drafts with a 90-second limit and turn them back off. The maximum per automatic draft is ten minutes. The agent's daily spending limit also applies. Stopping the daemon leaves the workspace on disk. The next command restarts it.

## What the assistant sees

Pass up to 32,768 characters of selected UTF-8 text on stdin. Use `--source` and `--anchor` to identify it. The revision defaults to the SHA-256 of the text unless you supply `--revision`. Use `--goal` for specific instructions. The selection, replies and results stay in Tasks.

Your main assistant can use connected background information, upcoming meetings, unfinished work and relevant facts in your private workspace. A review stays separate. This trial can't capture your current window, open a workbook, or write back into another app. Check dates, names and amounts before using a draft.

## Setup

The helper uses the existing Tasks service and a separate development identity under `target/local-handoff`. It disables the app registry, LAN discovery and relay. There is no public endpoint. Cleaning the build directory also removes the trial's data and identity.

The local Ollama service must already have `deepseek-r1:32b` or `llama3.1:latest`. Setup selects the first installed model in that order. The helper downloads nothing. To build missing binaries locally, run the following from the repository root.

```sh
cargo build --offline --locked -p tilo-local -p tilo-daemon -p tilo-cli \
  --bin tilo-local --bin tilo-runtime --bin tilo
"$trial" start
```

## Use from another client

Capture the current person and workspace with `TiloEngine.whose()`. Submit a selection through `submitHandoff` and keep the returned `TaskHandoff` reference. Use `recentHandoffs` to find it again, `handoffStatus` to read that result, and `requestReview`, `answerHandoff`, `continueHandoff` or `recoverAssignment` for the next step. Any other client needs access to the same authorized workspace.

`workspace/proposals#set-context-suggestions` takes `enabled` and `draftSeconds`. Older clients that enable suggestions without specifying a time still get suggestions only. A task explicitly proposed for approval waits for a decision. Accepting it assigns that same task.

## Repeat the tests

Run `python3 -B tools/tests/test_tilo_local_assignments.py -v` after building the binaries. Each case starts an isolated local daemon with a scripted model on loopback. No accounts or installed models are needed for the tests.

## Watch the assistant work through fictional days

The fixtures in [assistant-days](assistant-days) give each person a mix of messages, mail, calendar changes, notes and project updates. Each check advances the clock and adds just the information that has arrived. The assistant sees the person's earlier work. It never sees the expected result, the checks or future events.

Build the local binaries above and the analyzer test. Run the bench from the repository root with Ollama serving `llama3.1:latest` on loopback.

```sh
cargo test --locked -p tilo-app-host --lib --features agents,files --no-run
python3 -B tools/tilo-local/examples/assistant_bench.py --execute --out "$(mktemp -d)/trial"
```

Use `--case volunteer-shift` for one case, `--case overdue` for a promised update with no new messages, or `--days 1` for the first checkpoint of each case. Each run needs a new output directory. Read the full drafts and questions in `findings.md`. The raw observations, source references, task IDs, revisions and measured usage are in `observations.json`.

The analyzer first records what it asks Tasks to do. With `--execute`, a temporary workspace replays those requests through a private assistant. The test supplies the dispatch call. The model writes the actual result without tools. A client reads the task, restarts the daemon and reads it again. A reply that asks somebody else a question cannot count as asking the person to decide. Retiring a linked task requires proof of the same task's cancellation. Without `--execute`, the report shows what the assistant tried to start.

The checks catch missing citations, duplicate tasks, stale details, wrong result types and interruptions on quiet days. They check phrases and numbers. A passing draft can still be wrong, so read it for meaning. A failed scan gives no evidence about whether the assistant stayed quiet.

The default run uses no API key. An explicit `--openai` run reads a key once from standard input and sends the fictional material to OpenAI. It does not configure any Tilo workspace with the key. Keep real data out of the fixtures. `--requests` and `--tokens` lower the run limits. An interrupted request uses its full reservation when the provider reports no usage.

## Check what happens after a device disconnects

Run the following from the repository root. It starts a temporary daemon and uses the normal signed device connection. The fixture supplies just the model responses. The daemon discovers the work from a synced note, starts it, saves a draft, revises it and withdraws it after delivery. Another client reads the resulting task. The second test waits for the real minute timer while no client is connected. Neither test needs an API key.

```sh
cargo test --locked -p tilo-daemon --test it_workspace -- task_work_tests::context_assignments:: --include-ignored --test-threads=1
```
