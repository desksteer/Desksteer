# Contributing

Thanks for looking. The project is at an early stage and the code changes quickly, so please open an issue before a large change.

## Ground rules

- **Sign off your commits** (`git commit -s`). By signing off you certify the [Developer Certificate of Origin](https://developercertificate.org/): you wrote the change or have the right to submit it under the project's license (Apache-2.0).
- **The safety limits are not optional.** A change may not let a command reach the desktop without passing `policy.py`, and may not widen a policy without a clear reason in the pull request.
- **Evaluation changes need proof.** A new task comes with a check that reads real state and a scripted solution that passes through the same executor.
- **No results without records.** A number in a pull request or in the docs comes with the raw records that produced it.
- Pull requests are squash-merged.

## Running the checks

```bash
cd prototype
python3 eval/harness.py oracle --set 1
python3 eval/harness.py oracle --set 2
```

Both need a macOS test account with Cua Driver set up; see `prototype/eval/README.md`.
