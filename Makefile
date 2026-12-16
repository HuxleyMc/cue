.PHONY: app install test run

app:       ## Build and sign target/release/bundle/Cue.app
	scripts/bundle-mac.sh

install:   ## Build, copy to /Applications and open Cue
	scripts/bundle-mac.sh --install

test:
	cargo test --workspace

run:       ## Unbundled debug run (Accessibility is then tied to your terminal)
	cargo run -p cue
