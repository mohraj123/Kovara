SOROBAN_NETWORK ?= testnet
EXPECTED_NETWORK ?= testnet

.PHONY: check-network deploy-flow-rewards

check-network:
	@if [ "$(SOROBAN_NETWORK)" != "$(EXPECTED_NETWORK)" ]; then \
		echo "Refusing deploy: SOROBAN_NETWORK=$(SOROBAN_NETWORK) does not match EXPECTED_NETWORK=$(EXPECTED_NETWORK)"; \
		exit 1; \
	fi
	@echo "Network check passed: $(SOROBAN_NETWORK)"

deploy-flow-rewards: check-network
	cargo build -p kovara-flow-rewards --release --target wasm32-unknown-unknown
	@echo "Deploy guarded for network $(SOROBAN_NETWORK)"
