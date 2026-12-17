SOROBAN_NETWORK ?= testnet
EXPECTED_NETWORK ?= testnet

.PHONY: check-network deploy-flow-rewards test-resource-cost

check-network:
	@if [ "$(SOROBAN_NETWORK)" != "$(EXPECTED_NETWORK)" ]; then \
		echo "Refusing deploy: SOROBAN_NETWORK=$(SOROBAN_NETWORK) does not match EXPECTED_NETWORK=$(EXPECTED_NETWORK)"; \
		exit 1; \
	fi
	@echo "Network check passed: $(SOROBAN_NETWORK)"

deploy-flow-rewards: check-network
	cargo build -p kovara-flow-rewards --release --target wasm32-unknown-unknown
	@echo "Deploy guarded for network $(SOROBAN_NETWORK)"

# Locked SDK/host cost model; assertions fail the target on resource growth.
test-resource-cost:
	cargo test --locked -p kovara-price-vault --test history_cursor resource_cost -- --nocapture

# CT-42 — Soroban authorization matrix (success + no-state-change denial).
.PHONY: test-auth-matrix
test-auth-matrix:
	cargo test --locked -p kovara-sentinel-pool --test admin_transfer -- --nocapture
	cargo test --locked -p kovara-index --test updater_admin correction_authority_transfer -- --nocapture
