module {
  func.func @right() -> i64 attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 2 : i8
    %zret = arith.extui %const0 : i8 to i64
    return %zret : i64
  }
}
