module preserveCase {
  import preserve(BOUND = 12) as P from "../../quint/preserve"
  action init = P::init
  action step = any {
    all { Set(0).contains(P::turn), P::fill(0) },
    all { Set(1).contains(P::turn), P::fill(1) },
    all { Set(2).contains(P::turn), P::capture },
    all { Set(3).contains(P::turn), P::applyId(5) },
    all { Set(4).contains(P::turn), P::ackId(5) },
    all { Set(5, 8).contains(P::turn), P::lose },
    all { Set(6, 9).contains(P::turn), P::takeover },
    all { Set(7, 10).contains(P::turn), P::fence },
    all { Set(11).contains(P::turn), P::recover },
  }
  val LossIsFaultLocal = P::LossIsFaultLocal
}
