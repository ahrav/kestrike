# 2027-01-01. Credentials that AWS refuses are read anew at the spacing of a refresh, and no refused call is sent again

A 4xx reply that names one of six codes marks the credentials that signed
the request as refused, and the client's next calls read the role as they
do inside the last 10 minutes of its lifetime: at most once each 5 s, with
the same wait, and with the held credentials in use where the read fails
(`REFUSALS` and `Role::answered` in `crates/kestrike-aws/src/credentials.rs`,
`Client::heed` in `crates/kestrike-aws/src/client.rs`). The credentials of
a read that succeeds carry no mark.

Reason: a role asked the metadata service for new credentials by their
stated expiry alone. Where the role's sessions were revoked or the host
got another instance profile, each read stayed refused for hours while
the metadata service served good credentials, and a new process on the
same host read at once.

- The codes are `AccessDeniedException`, `ExpiredTokenException` and
  `UnrecognizedClientException` of DynamoDB and `UnauthorizedOperation`,
  `AuthFailure` and `RequestExpired` of EC2, which the guides of this
  repository name already. `InvalidSignatureException` is left out: a
  role's document gives a key and its secret together, so a signature that
  does not match is taken as a fault of the request and as no sign that
  new credentials would help. Nobody tried that against AWS.
- The cost where the role lacks the action: for each client that is
  refused, at most one read of the metadata service each 5 s of the host's
  wall clock while its credentials are unexpired, of three requests where
  it succeeds and fewer where it fails. The
  call that makes the read waits for it up to 500 ms and no longer than
  half the time the call has left.
- Each client marks its own credentials. A mark that all clients shared
  would save a client one refused call, and a client that is never refused
  needs none.
- A reply marks the held credentials only where they signed its request.
  Within one group of calls a refresh can replace them between two
  signatures, and the refusal of the replaced ones costs no further read.

Rejected: a second send of the refused call, which would make one call two
requests, and a restart of the process, which drops what the loop holds.
