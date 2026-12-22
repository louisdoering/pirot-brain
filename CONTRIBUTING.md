# Contributing to Pirot Brain

Thanks for helping! Pirot Brain is small and local-first, so changes are easy to try and review.

## Ground rules

1. **Local only.** No cloud calls, no telemetry. Everything stays on the user's computer.
2. **Originals are never touched.** Linked folders are read-only copies in `Sources/`.
3. **Private means private.** Notes under `Private/` or with `private: true` must never reach an AI.
4. **Keep answers small.** Agent-facing output is plain text with hard token budgets – don't make it chattier.

## Setup

```bash
git clone https://github.com/louisdoering/pirot-brain && cd pirot-brain
cargo test                    # 45 tests, should all pass
cargo run --release -- app    # opens the desktop window
cargo run --release -- ask "question"   # command-line use
scripts/build-mac.sh          # builds the macOS app bundle
```

The desktop UI lives in `ui/` (plain HTML/CSS/JS, no build step); the Rust side is in `src/`.

## Good first contributions

- Run it on **Linux or Windows** and report what breaks (the window uses `wry`, so it should be close).
- Improve error messages, docs, or the `pirot doctor` / `pirot heal` explanations.
- Add a test for a bug you found – small, focused tests are the easiest PRs to merge.
- Look for issues labelled **good first issue**.

## Pull requests

- One topic per PR, with a short description of *what* and *why*.
- `cargo test` must pass (CI runs it).
- Screenshots help a lot for UI changes.
- By contributing you agree that your work is released under the [MIT license](LICENSE).
