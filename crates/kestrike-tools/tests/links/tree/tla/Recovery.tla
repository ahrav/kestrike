------------------------------ MODULE Recovery ------------------------------
VARIABLES log

Init == log = <<>>

Fill(x) == log' = Append(log, x)
Land == log' = Tail(log)
Crash == log' = <<>>

Next == \/ \E x \in {1} : Fill(x) \/ Land \/ Crash

Spec == Init /\ [][Next]_log
=============================================================================
