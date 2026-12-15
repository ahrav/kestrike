module i4EbsSuffix {
  import suffix(BOUND = 13, UNCERTIFIED = 4) as X from "../../quint/suffix"
  action init = X::init
  action step = any {
    all { Set(0).contains(X::turn), X::fill(1, 1, false) },
    all { Set(1, 5, 8).contains(X::turn), X::seal },
    all { Set(2, 6, 9).contains(X::turn), nondet b = X::pending.oneOf() X::complete(b) },
    all { Set(3).contains(X::turn), X::startPass },
    all { Set(4).contains(X::turn), nondet r = X::live.filter(x => x.key == 1).oneOf() X::evict(r) },
    all { Set(7).contains(X::turn), X::fill(2, 1, false) },
    all { Set(10).contains(X::turn), X::publishPass },
    all { Set(11).contains(X::turn), X::lose },
    all { Set(12).contains(X::turn), X::recover },
  }
  val RecoveredIntact = X::RecoveredIntact
}
