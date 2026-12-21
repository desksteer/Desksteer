# Evaluation set

Two sets of 30 tasks each on four built-in macOS apps:

| App | Tasks per set | What a task asks | How success is decided |
|---|---|---|---|
| Calculator | 8 | compute a value | the program reads the display |
| TextEdit | 8 | type, replace, delete, save | the program reads the document or the file on disk |
| Finder (one test folder) | 7 | new folder, move to Trash, duplicate, open a subfolder | the program lists the folder |
| System Settings (read-only) | 7 | find and report a value | the answer is compared with what the system reports |

Success is never decided by the model saying it is done. A task the model ended with `fail` (it says it cannot complete it) is never counted as a success.

Every task has a scripted solution. `harness.py oracle` runs these through the same executor the model's commands go through. Run it before any model run: a task whose scripted solution fails would otherwise be counted as a model failure.

## Running

Use a separate macOS account. Grant Cua Driver its two permissions there, keep that account logged in, then from your own account:

```bash
export DESKSTEER_EVAL_SHELL="ssh -o BatchMode=yes tester@127.0.0.1"
export DESKSTEER_DRIVER_CMD="ssh -o BatchMode=yes tester@127.0.0.1 /Applications/CuaDriver.app/Contents/MacOS/cua-driver mcp --legacy-mcp"
python3 eval/harness.py prep
python3 eval/harness.py oracle --set 1
python3 eval/harness.py run --set 1 --out out/
```

Test files live in `~/desksteer-eval/work` of the test account.

To test the client program instead of the Python loop, add `--client` with the built program. Each task is then one `desksteer run --window PID:WINDOW_ID --no-confirm TASK`, and the same checks read the result:

```bash
python3 eval/harness.py run --set 1 --out out/ --client ../client/target/debug/desksteer
```

## Known limits

- The scripted solutions name buttons by their Simplified Chinese labels: the set was built on a Chinese-language macOS. The task instructions are in English.
- With the test account switched out (fast user switching), Finder's name editor cannot be driven, so no task renames a file or names a new folder.
- A test account that is switched out reports no display, so the harness reads the display resolution in the account it runs in.
- One run per task tells you little: the same configuration can differ by a few tasks between runs. Compare configurations on paired tasks and report the counts.
- Four built-in apps only. No browser, no third-party apps, no drag and drop.
