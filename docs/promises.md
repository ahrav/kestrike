# The promises of the object cache

A user of the cache can rely on each sentence below. The names I1 to I6 belong to these six.

- I1. A hit returns only verified bytes of a version that was published for the requested key and that no acknowledged invalidation covers.
- I2. An acknowledged invalidation holds across restarts, ownership changes, device replacement and the return of an old device.
- I3. Only the current owner serves or publishes, and a former owner's late work never makes stale bytes visible and never removes state its successor acknowledged.
- I4. Recovery exposes an object only when its bytes and the metadata that identifies them agree, whatever an interrupted write leaves on that device kind.
- I5. Saved state belongs to one device, a replacement starts a new generation, and a device it superseded is never served again.
- I6. After a crash or power cut, a healthy device opens again without operator action, and it opens warm when its saved state verifies and cold otherwise.

[The guarantees](durability-guarantees.md) says what each word of them means and what a run has shown. Where that page, a model or the code allows a behavior that a sentence here forbids, the sentence holds.
