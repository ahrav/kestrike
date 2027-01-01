# 2026-12-30. Size a full member from its booked block count

`block_volume::MemberLayout` gives the footprint and the relative byte
ranges of one full member without opening a device. The reservation uses
the booked block count, not the volume's current size: an older root, a
cut being written and a refill can keep pages beside the head. A layout
that fits says nothing about which bytes are durable or which member may
serve them.
