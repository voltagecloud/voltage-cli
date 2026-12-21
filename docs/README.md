# Voltage CLI documentation

Start with the [README](../README.md) for install and a quick start, or follow [getting started](getting-started.md) from install to a settled test payment.

## Do a task

- [Install](guides/install.md): platforms, download verification, building from source, credential stores, completions
- [Log in and use profiles](guides/login-and-profiles.md): browser login, API keys, scope, profiles, `voltage context`
- [Wallets](guides/wallets.md): create, inspect, ledger, policies, delete
- [Payments](guides/payments.md): receive, send, wait, invoices, quotes, prices
- [Stablecoin receives](guides/stablecoin-receives.md) for USDC and USDT
- [Requests](guides/requests.md): request bodies, friendly flags, filters, paging
- [Webhooks](guides/webhooks.md): create with a saved secret, events, deliveries, key rotation
- [Checkout](guides/checkout.md): session and stream tokens, events
- [Troubleshooting](guides/troubleshooting.md): what each exit code and error means, and the fix, and how to report a problem
- [Scripting](guides/scripting.md): JSON, `VOLTAGE_EXECUTE`, running without a person

## Look it up

- [Command reference](commands.md): every command and its API route
- [Output](reference/output.md): tables, the JSON envelope, stdout and stderr
- [Exit codes](reference/exit-codes.md)
- [Global flags](reference/global-flags.md): flags every command accepts
- [Environment variables](reference/environment.md): every `VOLTAGE_*` variable and what beats it
- [Configuration](reference/configuration.md): the configuration directory, credential stores, and the request journal

## Understand

- [Safety model](concepts/safety-model.md): `--execute`, described changes, payment IDs, Ctrl-C, redaction

## For AI agents

Use `--json` and branch on exit codes. Run a change without `--execute` to describe it (exit code 6), then send it with `--execute`. Never pass `--show-secrets`. For product concepts, see the [Voltage API docs](https://voltageapi.com/v1/docs).

## For contributors

- [Development guide](development.md): build, test, release
- [Style guide](quality.md): code conventions
