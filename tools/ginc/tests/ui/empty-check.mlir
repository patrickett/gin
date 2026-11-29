module {
  func.func @five() -> i64 attributes {llvm.passthrough = ["nounwind", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 5 : i64
    return %const0 : i64
  }
}
