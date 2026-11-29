# Background Task

An example of **jobs: slow work in the background**.

Counting the primes below a limit takes a while, so it runs as a job whose
work is one of the app's own actions, `count_batch`. The framework calls it
batch after batch, with or without a window of the app, and each batch says
how far the count has got. The window reads the job with `engine.job`, which
draws a spinner while it runs and the result once it ends. `engine.cancel`
stops it after the batch in progress, and starting again stops the count
before, so a slow answer never stands in for a newer one.

The limit is resource state: durable, synced and undoable, and kept to 2 to
50,000,000 for every write, whether from the field, an agent or a script.
Count and Cancel are actions like any other. `count` starts a count and
waits on its job with `engine.wait`, so an agent that asks gets the number
back once the job ends.

Read:

- `app.tl`: the work as plain functions, the job, the window that follows it.
- `crates/lang/tilolang-tilo/tests/example_background_task.rs`: the work
  itself, a press and its spinner and result, a cancelled count, an agent's
  count, and the limit's range and durability.

Start your own app from it:

```bash
tilolang new my-app --from-example background-task
```

Run and verify it in the Tilo checkout:

```bash
tilolang run examples/apps/background-task
tilolang check examples/apps/background-task
```

`tilolang examples` lists every example.
