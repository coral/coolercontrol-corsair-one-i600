PLUGIN_ID  := corsair-one-i600
PLUGIN_DIR ?= /var/lib/coolercontrol/plugins/$(PLUGIN_ID)
CARGO      ?= cargo
BIN        := target/release/$(PLUGIN_ID)

.PHONY: build install uninstall clean

build:
	$(CARGO) build --release --locked

# Run as: make && sudo make install
install:
	@test -f $(BIN) || { echo "Run 'make' first (as your user, not root)."; exit 1; }
	install -Dm755 $(BIN) $(DESTDIR)$(PLUGIN_DIR)/$(PLUGIN_ID)
	install -Dm644 manifest.toml $(DESTDIR)$(PLUGIN_DIR)/manifest.toml
	@if [ -z "$(DESTDIR)" ]; then \
		systemctl restart coolercontrold && echo "Installed. CoolerControl restarted and is now running the plugin."; \
	fi

uninstall:
	rm -rf $(DESTDIR)$(PLUGIN_DIR)
	@if [ -z "$(DESTDIR)" ]; then systemctl restart coolercontrold; fi

clean:
	$(CARGO) clean
