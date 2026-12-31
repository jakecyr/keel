use super::*;
use crate::project::Project;
const EXAMPLE: &str = include_str!("../examples/data.keel");
#[test]
fn data_and_generics_move_cleanup_and_short_circuit() {
    let source = format!(
        "{EXAMPLE}\n{}",
        r#"
struct Batch { responses: Result<Text, Text>, values: List<Int>, item: User }
enum Name { Ok(Text), Err(Text) }
fn identity<T>(v: take T)->T { return take v }
fn nested<A,B>(a: take A,b: take B)->A {return identity(take a)}
fn parse_name(input: take Result<Text, Text>)->Name {
    let text=take input?
    return Name.Ok(take text)
}
fn numeric(name: take Name) -> Result<Int, Text>
    ensures result != result.ok(999) {
    let text: Text = take name?
    let n = text.parse_int(text)?
    return result.ok(n+1)
}
fn convert(input: read Text)->Result<Text,Text>{
    let n = text.parse_int(input)?
    return result.text_ok(text.from_int(n))
}
property "input" (n in gen.int(min: -500,max: 500)){
    let s=text.from_int(n)
    assert convert(s)==result.text_ok(text.clone(s))
    assert numeric(parse_name(result.text_ok(text.clone(s)))) == result.ok(n+1)
    assert numeric(parse_name(result.text_err(text.clone(s)))) == result.err(text.clone(s))
    let batch = Batch(result.text_err(text.clone(s)),[n,n],User(n,text.clone(s),[1]))
    let copy=nested(Batch.clone(batch), identity(text.clone(s)))
    assert same(batch,copy)
    assert Batch.responses(copy)==result.text_err(text.clone(s))
    var xs=Batch.values(copy)
    list.push(edit xs,4)
    assert Batch.values(copy)==[n,n]
    assert identity(option.some(n))==option.some(n)
    assert identity(result.ok(n))==result.ok(n)
    assert identity(true)
    assert choose(true, [n], []) == [n]
}
"#
    );
    let (p, a) = checked(&source).unwrap();
    let r = test_engine(&source, &p, &a, &["--engine".into(), "both".into()]).unwrap();
    assert_eq!(r["status"], "TESTED", "{r}");
    stdlib_tests::sanitized_suite(&source);
    let report = inspect(&source, &p, &a, &[]).unwrap();
    assert_eq!(report["types"][0]["name"], "User");
    assert_eq!(report["types"][1]["tagged"], true);
}

#[test]
fn reject_wrong_type_missing_arm_alias_and_error_escape() {
    for (source, kind) in [
        (
            "struct A {n:Int} struct B {n:Int} test \"bad\" {assert A(1)==B(1)}",
            "type_mismatch",
        ),
        ("struct A {n:Int, n:Text}", "syntax"),
        ("struct A {a:A}", "syntax"),
        (
            "enum A {X(Int),Y} fn f(a: read A){match a {X(v)=>{}}}",
            "non_exhaustive_match",
        ),
        (
            "enum A {X(Text)} fn f(a: read A)->Text{match a {X(v)=>{return take v}}}",
            "invalid_move",
        ),
        (
            "enum A {X(Text)} fn f(){let n=\"a\" let a=A.X(take n) assert n==\"x\"}",
            "use_after_move",
        ),
        (
            "fn f<T>(x: read T,y: read T){} test \"bad\" {f(1,true)}",
            "type_mismatch",
        ),
        ("fn f<T>(x: read T)->T{return x}", "ownership"),
        ("fn f<T>(x: take T)->Int{return x + 2}", "type_mismatch"),
        ("fn f<T>(x: edit T){}", "parameter_mode"),
        ("fn f(){let n=result.ok(1)?}", "propagation"),
        (
            "fn f()->Result<Int,Text>{let n=1? return result.ok(n)}",
            "propagation",
        ),
        (
            "enum A{Ok(Text),Err(Int)} fn f()->A{let n=result.ok(1)? return A.Err(n)}",
            "propagation",
        ),
        (
            "test \"bad\" {let n = result.ok(1)? assert false}",
            "test_return",
        ),
    ] {
        rejected(source, kind);
    }
}

#[test]
fn cross_file_types_preserve_project_boundaries_and_invalidate_affected_checks() {
    let temp = Temp::new().unwrap();
    let base = temp.0.join("base.keel");
    fs::write(&base, "struct Pair {a:Int,b:Int}").unwrap();
    fs::write(temp.0.join("keel.json"),r#"{"schema":1,"name":"records","entry":"base.keel","sources":["use.keel"],"tests":["test.keel"]}"#).unwrap();
    fs::write(
        temp.0.join("use.keel"),
        "fn first(x:read Pair)->Int{return Pair.a(x)}",
    )
    .unwrap();
    fs::write(
        temp.0.join("test.keel"),
        "test \"case\" { let p:Pair = Pair(1,2) assert first(p)==1 }",
    )
    .unwrap();
    let src = Project::load(&temp.0).unwrap().source;
    let (old, analysis) = checked(&src).unwrap();
    let changed = src.replace("a:Int,b:Int", "b:Int,a:Int");
    let (p, a) = checked_with_previous(
        &changed,
        Some(check::Previous {
            source: &src,
            program: &old,
            analysis: &analysis,
        }),
    )
    .unwrap();
    assert_eq!(a.reused_declarations, 0);
    let r = test_engine(
        &changed,
        &p,
        &a,
        &[
            "--since".into(),
            temp.0.display().to_string(),
            "--engine".into(),
            "both".into(),
        ],
    )
    .unwrap();
    assert_eq!(r["status"], "FAILED");
    assert_eq!(r["selection"]["types_changed"], true);
    assert_eq!(r["differential"]["status"], "TESTED");
}

#[test]
fn pipeline_native_reference_and_sanitizers() {
    let source = include_str!("../examples/pipeline.keel");
    let (program, analysis) = checked(source).unwrap();
    let report = test_engine(
        source,
        &program,
        &analysis,
        &["--engine".into(), "both".into()],
    )
    .unwrap();
    assert_eq!(report["status"], "TESTED", "{report}");
    assert_eq!(report["differential"]["status"], "TESTED");
    super::stdlib_tests::sanitized_suite(source);
}

#[test]
fn type_bounds_closure_borrows_and_checked_conversions() {
    for (bad, kind) in [
        ("fn f()->Float{return 1}", "type_mismatch"),
        ("fn f(){assert 1.0 == 1}", "type_mismatch"),
        ("fn f(){let x=1e309}", "float_literal"),
        (
            "trait Row{x:Int} struct Bad{x:Text} fn get<T:Row>(v:read T)->Int{return Row.x(v)} fn f(){get(Bad(\"hi\"))}",
            "trait_bound",
        ),
        (
            "struct Box<T>{v:T} fn f(){let x:Box<Text> = Box<Int>(1)}",
            "type_mismatch",
        ),
        (
            "fn f(){let t=\"x\" let xs=list.map([1],|x| text.len(take t))}",
            "invalid_move",
        ),
        ("fn f(){let xs=list.filter([1],|x|x+1)}", "type_mismatch"),
        (
            "fn f(){var xs=[1] let ys=list.map(xs,|x| list.sum(take xs))}",
            "borrow_conflict",
        ),
        (
            "fn f(){let q=channel.new(1) channel.close(edit q)}",
            "immutable",
        ),
        (
            "fn f(){var q=channel.new(1) channel.try_send(edit q,channel.len(q))}",
            "borrow_conflict",
        ),
    ] {
        rejected(bad, kind)
    }
    let src = r#"
test "tiny" { assert U8.from_int(255)+U8.from_int(1)==U8.from_int(0) }
test "negative" { assert I8.from_int(-129)==I8.from_int(0) }
test "wide" { assert float.to_int(9.223372036854776e18)==0 }
test "infinite" { assert 1e308 * 100.0 == 0.0 }
test "divide" { assert 1.0 / -0.0 == 0.0 }
test "bounds" { assert bytes.sum("x",1,0)==0 }
test "capacity" { var q=channel.new(0) channel.close(edit q) }
"#;
    let (program, analysis) = checked(src).unwrap();
    let report = test_engine(
        src,
        &program,
        &analysis,
        &["--engine".into(), "both".into()],
    )
    .unwrap();
    assert_eq!(report["differential"]["status"], "TESTED", "{report}");
    for (i, kind) in [
        "overflow",
        "overflow",
        "overflow",
        "overflow",
        "division_by_zero",
        "bounds",
        "channel_capacity",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(report["tests"][i]["failure"]["kind"], *kind, "{report}");
    }
}
