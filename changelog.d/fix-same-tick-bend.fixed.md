- `sm-fixes`: the recenter-bend detector reads bends that share a timestamp as one step, the last
  of them, so a return squeezed into one tick in shuffled order is still found when it stops short
  of center.
