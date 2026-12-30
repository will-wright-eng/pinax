.DEFAULT_GOAL := help

CARGO        ?= cargo
CARGO_FLAGS  := --all-features --locked
CLIPPY_FLAGS := --all-targets $(CARGO_FLAGS) -- -D warnings
WORKFLOWS    := .github/workflows
SCHEMA       := graphql/schema.graphql
SCHEMA_URL   := https://docs.github.com/public/fpt/schema.docs.graphql

require = @command -v $(1) >/dev/null || { echo "$(1) is missing, run: brew install $(1)"; exit 1; }

##@ General

.PHONY: help
help: ## Show this help
	@awk 'BEGIN {FS = ":.*## "; print "Usage: make <target>"} \
		/^##@ / {printf "\n%s\n", substr($$0, 5)} \
		/^[a-zA-Z0-9_-]+:.*## / {printf "  %-12s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

.PHONY: install
install: ## Install or update the pinax command
	$(CARGO) install --path . --locked

##@ Development

.PHONY: run
run: ## Run from source, for example: make run ARGS="list --queue"
	@$(CARGO) run --quiet --locked -- $(ARGS)

.PHONY: fmt
fmt: ## Format the source
	$(CARGO) fmt --all

.PHONY: schema
schema: ## Update the copy of GitHub's GraphQL schema
	curl -fo $(SCHEMA) $(SCHEMA_URL)

##@ Checks

.PHONY: check
check: lint test ## Run lint and test, before every commit

.PHONY: lint
lint: ## Check formatting and run clippy
	$(CARGO) fmt --all --check
	$(CARGO) clippy $(CLIPPY_FLAGS)

.PHONY: test
test: ## Run the tests
	$(CARGO) test $(CARGO_FLAGS)

.PHONY: audit
audit: deny workflows ## Check dependencies and workflows, after changing either

.PHONY: deny
deny: ## Check dependency licenses and advisories (needs cargo-deny)
	$(call require,cargo-deny)
	$(CARGO) deny check

.PHONY: workflows
workflows: ## Check the GitHub workflows (needs zizmor)
	$(call require,zizmor)
	zizmor $(WORKFLOWS)
