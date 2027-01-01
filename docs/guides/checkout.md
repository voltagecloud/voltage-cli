# Checkout

Checkout commands use their own credentials and never fall back to your account. Provide a session token through `VOLTAGE_CHECKOUT_TOKEN` and a stream token through `VOLTAGE_STREAM_TOKEN`, or read either from a private file or stdin with `--token-file PATH` / `--token-file -`. Pass `--origin https://shop.example.com` when the session requires a browser origin.

```sh
voltage checkout sessions get SESSION_ID --token-file ./session.token
voltage checkout events watch --token-file - < ./stream.token
```

`checkout sessions get` retries while the session projection is being created, following the API's retry hints. When the API rejects `--origin` with `checkout_origin_forbidden`, check the session's allowed origins with `voltage checkout sessions allowed-origins SESSION_ID`.

`checkout events watch` streams server-sent events as `outcome: event` envelopes until the connection closes or `--timeout` passes; it does not reconnect. Reaching `--timeout` after the stream connects exits with code 5 (timeout) while keeping events already written; a real stream disconnect exits with code 4, a clean close exits with code 0, and Ctrl-C exits with code 130.

Related: [output reference](../reference/output.md), [exit codes](../reference/exit-codes.md).
