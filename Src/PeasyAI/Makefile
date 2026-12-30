.PHONY: deps-check test-contracts test-unit test

deps-check:
	python3 scripts/check_dependencies.py

test-contracts:
	bash scripts/run_contract_tests.sh

test-unit:
	PYTHONPATH=src python3 -m pytest tests/ -v

test: test-unit test-contracts
