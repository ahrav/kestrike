# The promises of the object cache

The object cache has to keep each promise below, on each device kind: `ebs`, `nvme` and `hdd`. A record elsewhere writes the word ahead of the name, as `promise I2`. The guarantees I1 to I13 of the trait `Disk` are other statements, and a record writes one of those as `guarantee I2`.

- I1. A hit returns only verified bytes of a version that was published for the requested key and that no acknowledged invalidation covers.
- I2. An acknowledged invalidation holds across restarts, ownership changes, device replacement and the return of an old device.
- I3. Only the current owner serves or publishes, and a former owner's late work never makes stale bytes visible and never removes state its successor acknowledged.
- I4. Recovery exposes an object only when its bytes and the metadata that identifies them agree, whatever an interrupted write leaves on that device kind.
- I5. Saved state belongs to one device, a replacement starts a new generation, and a device it superseded is never served again.
- I6. After a crash or power cut, a healthy device opens again without operator action, and it opens warm when its saved state verifies and cold otherwise.
