module i1EbsKeyops {
  import keyops(BOUND = 9, UNITS = 2) as K from "../../quint/keyops"
  action init = K::init
  action step = any {
    all { Set(0).contains(K::turn), K::begin },
    all { Set(1).contains(K::turn), K::reserve(1) },
    all { Set(2).contains(K::turn), K::receive(1) },
    all { Set(3).contains(K::turn), K::writeDone(0, true) },
    all { Set(4).contains(K::turn), K::publish(1, 2) },
    all { Set(5, 8).contains(K::turn), K::lookup },
    all { Set(6).contains(K::turn), K::invalidate },
    all { Set(7).contains(K::turn), K::release(0) },
  }
  val HitIsLive = K::HitIsLive
}
