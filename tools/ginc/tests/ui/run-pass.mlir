// gin module: ui_fixture
module {
  func.func @"ui_fixture.start"() -> (i8 {llvm.zeroext}) attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 5 : i8
    return %const0 : i8
  }
}
