module {
  func.func @right() -> (i8 {llvm.zeroext}) attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 2 : i8
    return %const0 : i8
  }
}
