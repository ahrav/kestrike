#!/bin/bash
set -u
cell=${1:-}; [ -n "$cell" ] || exit 2
size=${cell%%.*}; rest=${cell#*.}; draw=${rest%%.*}; arm=none; state=put
case $rest in *.*) arm=${rest#*.} ;; esac
case $arm in *.*) state=${arm#*.}; arm=${arm%%.*} ;; esac
case $size in
  n600k) echo KEYS70=600000 ;;
  n600kq) echo KEYS70=600000; echo SLOTS72=125 ;;
  n600kh) echo KEYS70=600000; echo SLOTS72=200 ;;
  *) exit 3 ;;
esac
case $draw in
  twicehot) echo DRAW70=twice; echo MEDIA70=hot ;;
  allhot) echo DRAW70=all; echo MEDIA70=hot ;;
  *) exit 3 ;;
esac
case $arm in
  g[0-9]*)
    k=${arm#g}
    case $k in *[!0-9]*) exit 3 ;; esac
    echo "GROUP71=$k"; echo "PAIRPROF_FLIGHTS=$k"; echo "PAIRPROF_RATE=1000000000" ;;
  *) exit 3 ;;
esac
case $state in
  put) ;;
  aged) echo AGE72=100 ;;
  tree) echo LOAD72=tree ;;
  carried) echo LOAD72=carried ;;
  agedtree) echo AGE72=100; echo LOAD72=tree ;;
  agedcarried) echo AGE72=100; echo LOAD72=carried ;;
  *) exit 3 ;;
esac
