# shipcased

Turn a Playwright trace into a step-by-step usage guide with annotated screenshots, for people who did not build the feature.

> Working name. Early: only the `guide` command exists. The model-written text, release note, GitHub Action and video in `docs/plan.md` are not built yet.

Built on [assertrust](https://github.com/BeyondFolder/assertrust)'s engine (Apache-2.0).

## `shipcased guide`

```sh
shipcased guide --trace test-results/ --out guide/
```

Needs no API key and no network. It reads Playwright traces and writes:

- `guide/guide.html`: one page anyone can open, with every screenshot embedded. Send it as a file.
- `guide/guide.md`: the same guide in Markdown, with images in `guide/steps/`.
- `guide/steps/01.jpg`, `02.jpg`, …: one screenshot per step, with the element to click or type in highlighted.
- `guide/steps.json`: the steps as data (schema in `docs/architecture.md`).

`--trace` takes one `trace.zip` or a Playwright `test-results/` directory (every `trace*.zip` under it, sorted by path). `--title` sets the guide's title.

### What your tests need

- Traces on: `use: { trace: 'on' }` in `playwright.config.ts`. Screenshots are part of the trace unless you set `screenshots: false`; without them the guide is text only.
- Fast tests can end before the screencast shows their last change, so the last steps may show the page from just before. `use: { launchOptions: { slowMo: 100 } }` (a 100 ms pause after each action) fixed it for the demo app, at the cost of slower runs; you can set it only in the run that makes the guide.
- Human step titles help most: each `test.step('Create the invoice', …)` becomes a heading.
- Locators that read well (`getByRole('button', { name: 'Create invoice' })`, `getByLabel('Customer')`) become sentences like "Click the **Create invoice** button." A CSS selector is shown as it is.

What becomes a step: navigations, clicks, typing, key presses, choosing an option, ticking a checkbox, hovering and uploads. A passing `expect` becomes a "You should see" line under the step before it.

### Try it on the demo app

`examples/demo-app` is a small invoices screen with two Playwright tests.

```sh
cd examples/demo-app
npm install
npx playwright install chromium
npx playwright test
cd ../..
cargo run -- guide --trace examples/demo-app/test-results --out out
```

Then open `out/guide.html`.

## Building

Rust (edition 2024, 1.97.1 or newer):

```sh
cargo build --release
cargo test
```

How it works, and the trace format facts it relies on: `docs/architecture.md`.

## License

Apache-2.0.
