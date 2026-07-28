# jackfield — build panel
# Targets: build run test validate docker-build docker-run clean

IMAGE ?= jackfield:latest
PORT  ?= 8402
VOLUME ?= jackfield-data

.PHONY: build run test validate docker-build docker-run clean

## build: release binary at target/release/jackfield
build:
	cargo build --release

## run: dev server on :8402 (dev mode is the default; key + tokens print to stdout)
run:
	cargo run

## test: unit + integration tests
test:
	cargo test

## validate: check every catalog manifest, exit 1 listing every problem
validate:
	cargo run -- --validate

## docker-build: multi-stage image, binary only (assets embedded)
docker-build:
	docker build -t $(IMAGE) .

## docker-run: run the image; SQLite lives on the named volume
docker-run:
	docker run --rm -p $(PORT):8402 -v $(VOLUME):/data $(IMAGE)

## clean: drop build artifacts (leaves ./data alone)
clean:
	cargo clean
