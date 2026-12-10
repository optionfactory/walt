build:
	@cargo build

build-release:
	@cargo build --release --target x86_64-unknown-linux-musl

test:
	@cargo test

run:
	@cargo run

clean:
	-@rm -rf target/

.PHONY: build build-release test run clean
