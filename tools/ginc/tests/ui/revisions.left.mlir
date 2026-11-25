module {
  func.func @left() -> i64 attributes {llvm.passthrough = ["nounwind", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 1 : i64
    return %const0 : i64
  }
}
