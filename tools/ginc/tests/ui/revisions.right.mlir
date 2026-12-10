module {
  func.func @right() -> i64 attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 2 : i64
    return %const0 : i64
  }
}
