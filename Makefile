BINARY := wen
INSTALL_DIR := $(HOME)/.local/bin

.PHONY: all build install run clean wen

all: build

build:
	cargo build --release

wen: install

install: build
	mkdir -p $(INSTALL_DIR)
	install -m 755 target/release/$(BINARY) $(INSTALL_DIR)/$(BINARY)

run:
	cargo run --release

clean:
	cargo clean
