// 화면 파일에서 함수·JSX 한 조각만 꺼내, 바깥 값(names)을 모의로 넣어 실행한다. 웹뷰는 띄우지 않는다.
import { readFileSync } from "node:fs";
import ts from "typescript";

export function open(name) {
  const text = readFileSync(new URL(`../src/${name}`, import.meta.url), "utf8");
  const source = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const find = (test, from = source) => {
    const found = [];
    const visit = (node) => {
      if (test(node)) found.push(node);
      ts.forEachChild(node, visit);
    };
    visit(from);
    return found;
  };
  const variable = (id) => {
    const [node, ...more] = find((n) => ts.isVariableDeclaration(n) && n.name.getText(source) === id);
    if (!node || more.length) throw new Error(`${name}: ${id}`);
    return node.initializer;
  };
  const code = (node) => node.getText(source);
  /** useCallback은 안의 함수만 쓴다. */
  const run = (node, scope) => {
    const inner = ts.isCallExpression(node) && code(node.expression) === "useCallback" ? node.arguments[0] : node;
    const js = ts.transpileModule(`const value = (${code(inner)});`, {
      compilerOptions: { target: ts.ScriptTarget.ESNext, module: ts.ModuleKind.ESNext, jsx: ts.JsxEmit.React },
      fileName: "part.tsx",
    }).outputText;
    return new Function(...Object.keys(scope), `${js}\nreturn value;`)(...Object.values(scope));
  };
  /** 안에서 call을 부르는 버튼의 onClick */
  const click = (call) => {
    const [node, ...more] = find((n) => ts.isJsxAttribute(n) && code(n.name) === "onClick" &&
      find((c) => ts.isCallExpression(c) && code(c.expression) === call, n).length > 0);
    if (!node || more.length) throw new Error(`${name}: ${call}`);
    return node.initializer.expression;
  };
  /** useState로 만든 값의 처음 값(또는 만드는 함수) */
  const state = (id) => {
    const [node] = find((n) => ts.isVariableDeclaration(n) && ts.isArrayBindingPattern(n.name) &&
      code(n.name.elements[0]) === id);
    if (!node) throw new Error(`${name}: ${id}`);
    return node.initializer.arguments[0];
  };
  /** 안에서 call을 부르는 첫 useEffect의 함수 */
  const effect = (call) => {
    const [node] = find((n) => ts.isCallExpression(n) && code(n.expression) === "useEffect" &&
      find((c) => ts.isCallExpression(c) && code(c.expression) === call, n).length > 0);
    if (!node) throw new Error(`${name}: ${call}`);
    return node.arguments[0];
  };
  return { variable, click, state, effect, run };
}
