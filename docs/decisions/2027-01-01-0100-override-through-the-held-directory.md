# 2027-01-01. A release writes the override through the function's directory that it holds

A release holds the directory of each recorded device's PCI function open from
ahead of its last checks. It compared the address with that directory ahead of
each driver write, and wrote `driver_override` by the address. A function that
took the address between the two got the write. A bind's own rollback wrote
through the held directory already.

**Both write through the held directory now.** The write reaches the function
that was compared, or it fails with the error of the host. Behind its closing
read the restore of a device compares the address once more and answers
`Changed` where another function stands there. Reason: that read goes by the
address, and a function that shows the recorded driver and override would pass
it. The record then stays. A device that the release passes over, and one whose
restore fails ahead of that read, gets no such look.

**The limits that stay.** The `bind` and `unbind` files of a driver take an
address, so a function that takes the address between the comparison and one of
those two writes still gets it, as the bind runbook says of a bind. The
comparison holds the device and inode of the function's directory, and not the
mount of the attribute below it.

**The guards of the measuring cell take two path forms of an override,**
compared as path components, while a function stands at the recorded address.
One is the address's own path, as before, since the cell is laid over an older
commit too, whose release writes by it. That write looks the address up once
more behind the guard, so over that older release a function that comes to the
address in between gets it. The other is the path of a descriptor of the
calling thread, where that descriptor holds the directory that stands at the
recorded address. Every other form is refused, a link to that function among
them. Reason: the guard forwards the path that it was given, and the name
behind any other form can turn between the look and the write.

**A start of the cell hands the reasons of its submission to its caller:** those
that `submit_bound` returned. An empty list is a refused open with no other
fault that the launch knows of. An end ahead of the submission is told by the
launch itself, as before. Reason: a caller that read the exit alone could not
tell a refused open from one whose `OPEN` line failed. The start that has to be
refused as waiting behind a refused planned handoff reads the list and fails
beside any reason. It holds no reading of a clock against the line that it
wrote, so its caller still holds the step to the line and its time.
