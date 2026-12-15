module joinCase {
  import coveragePreserve(BOUND = 19) as J from "../../quint/joins"
  action init = J::init
  action step = any {
    all { J::turn == 0, J::fill(0) },
    all { J::turn == 1, J::fill(1) },
    all { J::turn == 2, J::capture },
    all { J::turn == 3, J::publish },
    all { J::turn == 4, J::settle },
    all { J::turn >= 5, J::step },
  }
  val InvalidationNotReinstated = J::InvalidationNotReinstated
}
