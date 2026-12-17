// gin module: ui_fixture
module {
  func.func @"ui_fixture.start"() -> i64 attributes {llvm.passthrough = ["nounwind", "no-builtins", ["memory", "0"], "willreturn"]} {
    %const0 = arith.constant 5 : i8
    %zret = arith.extui %const0 : i8 to i64
    return %zret : i64
  }
}
