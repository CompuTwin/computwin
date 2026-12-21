import test from 'node:test';
import assert from 'node:assert/strict';
import { extractPython } from '../../../packages/python-adapter/build/index.js';
const extract=(text,version=1)=>extractPython({uri:'file:///scopes.py',text,buffer_origin:'editor',document_version:version});

test('method annotations use the class environment while method bodies use enclosing lexical scopes',async()=>{
 const result=await extract('class C:\n    from memdev_hints import workload as task\n    @task(target="class_worker")\n    async def method(self):\n        @task(target="not_a_closure")\n        def inner(): pass\n');
 assert.deepEqual(result.declarations.map(d=>({...d.intent})),[{target_role:'class_worker'}]);
 assert.deepEqual(result.scopes.filter(s=>s.kind==='symbol').map(s=>s.symbol),['C.method','C.method.inner']);
});
test('a later local assignment shadows an imported alias throughout a nested function environment',async()=>{
 const text='from memdev_hints import workload as task\ndef outer():\n    @task(target="must_not_resolve")\n    def inner(): pass\n    task = fake\n';
 const result=await extract(text);assert.deepEqual(result.declarations,[]);assert.ok(result.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'));
});
test('nested classes do not inherit annotation aliases from an outer class namespace',async()=>{
 const result=await extract('class Outer:\n    from memdev_hints import workload as task\n    class Inner:\n        @task(target="not_a_lexical_binding")\n        def method(self): pass\n');
 assert.equal(result.extraction.state,'supported');
 assert.deepEqual(result.declarations,[]);
 assert.deepEqual(result.diagnostics,[]);
 assert.deepEqual(result.scopes.filter(s=>s.kind==='symbol').map(s=>s.symbol),['Outer.Inner.method']);
});
test('nested classes retain module and function annotation aliases despite outer class shadowing',async()=>{
 for(const text of [
  'from memdev_hints import workload as task\nclass Outer:\n    task = fake\n    class Inner:\n        @task(target="lexical_worker")\n        def method(self): pass\n',
  'def enclosing():\n    from memdev_hints import workload as task\n    class Outer:\n        task = fake\n        class Inner:\n            @task(target="lexical_worker")\n            def method(self): pass\n',
 ]){
  const result=await extract(text);
  assert.equal(result.extraction.state,'supported');
  assert.deepEqual(result.declarations.map(d=>({...d.intent})),[{target_role:'lexical_worker'}]);
  assert.deepEqual(result.diagnostics,[]);
 }
});
test('scope inventory includes positional-only, keyword-only, variadic and async parameters',async()=>{
 const result=await extract('async def f(a, /, b=0, *args, c=1, **kwargs):\n    pass\n');
 assert.deepEqual(result.scopes.filter(s=>s.kind==='parameter').map(s=>s.parameter),['a','b','args','c','kwargs']);
});
test('edited source inventories equal a fresh parse and retain exact Unicode CRLF spans',async()=>{
 const before='def f(x):\r\n    return "😀"\r\n',after='# é😀\r\n'+before;
 const first=await extract(before),edited=await extract(after,2),fresh=await extract(after,2);
 assert.notEqual(first.source.sha256,edited.source.sha256);assert.deepEqual(edited,fresh);
 const scope=edited.scopes.find(s=>s.kind==='symbol');assert.equal(after.slice(scope.span.start,scope.span.end),'def f(x):\r\n    return "😀"');
});

test('every alternative and exception suite preserves its functions, parameters and static hints',async()=>{
 const text='from memdev_hints import workload as task\n'
  +'if enabled:\n    @task(target="first")\n    def first(x): pass\n'
  +'elif fallback:\n    @task(target="second")\n    def second(x): pass\n'
  +'else:\n    @task(target="last")\n    def last(x): pass\n'
  +'try:\n    pass\nexcept Exception:\n    @task(target="error")\n    def error(x): pass\n'
  +'else:\n    @task(target="success")\n    def success(x): pass\n'
  +'finally:\n    @task(target="cleanup")\n    def cleanup(x): pass\n'
  +'for item in values:\n    pass\nelse:\n    @task(target="empty")\n    def empty(x): pass\n';
 const result=await extract(text),names=['first','second','last','error','success','cleanup','empty'];
 assert.deepEqual(result.scopes.filter(s=>s.kind==='symbol').map(s=>s.symbol),names);
 assert.deepEqual(result.scopes.filter(s=>s.kind==='parameter').map(s=>[s.symbol,s.parameter]),names.map(name=>[name,'x']));
 assert.deepEqual(result.declarations.map(d=>d.intent.target_role),names);
 assert.deepEqual(result.diagnostics,[]);
 for(const scope of result.scopes)assert.match(text.slice(scope.span.start,scope.span.end),scope.kind==='symbol'?/@task/:/^x$/);
});

test('match alternatives are inventoried even when their bindings remain conservative',async()=>{
 const result=await extract('match value:\n    case 1:\n        def first(x): pass\n    case _:\n        def other(y): pass\n');
 assert.deepEqual(result.scopes.filter(s=>s.kind==='symbol').map(s=>s.symbol),['first','other']);
 assert.deepEqual(result.scopes.filter(s=>s.kind==='parameter').map(s=>s.parameter),['x','y']);
});

test('comprehension and lambda-local bindings do not shadow enclosing annotation aliases',async()=>{
 for(const expression of ['[task for task in values]','{task for task in values}','{task: task for task in values}','(task for task in values)','[1 for destinations[task] in values]','lambda: (task := fake)']){
  const text='from memdev_hints import workload as task\nvalue = '+expression+'\n@task(target="worker")\ndef work(): pass\n';
  const result=await extract(text);
  assert.deepEqual(result.declarations.map(d=>({...d.intent})),[{target_role:'worker'}],expression);
  assert.deepEqual(result.diagnostics,[],expression);
 }
});

test('comprehension walrus assignments and lambda defaults still rebind the enclosing alias',async()=>{
 for(const expression of ['[(task := value) for value in values]','lambda x=(task := fake): x']){
  const result=await extract('from memdev_hints import workload as task\nvalue = '+expression+'\n@task(target="must_not_resolve")\ndef work(): pass\n');
  assert.deepEqual(result.declarations,[],expression);
  assert.ok(result.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'),expression);
 }
 const mutated=await extract('import memdev_hints as hints\nvalues = [1 for hints.workload in replacements]\n@hints.workload(target="must_not_resolve")\ndef work(): pass\n');
 assert.deepEqual(mutated.declarations,[]);
 assert.ok(mutated.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'));
});

test('generic type parameters shadow hint names in annotations and lexical bodies',async()=>{
 const imports='from typing import Annotated\nfrom memdev_hints import PreferMemory, workload as task\n';
 for(const body of [
  'def f[Annotated](x: Annotated[int, PreferMemory("ram")]): pass\n',
  'def f[*PreferMemory](x: Annotated[int, PreferMemory("ram")]): pass\n',
  'def outer[task]():\n    @task(target="not_a_hint")\n    def inner(): pass\n',
  'class C[Annotated]:\n    def method(self, x: Annotated[int, PreferMemory("ram")]): pass\n',
 ]){
  const result=await extract(imports+body);
  assert.equal(result.extraction.state,'supported',body);
  assert.deepEqual(result.declarations,[],body);
  assert.ok(result.diagnostics.some(d=>d.code==='UNRESOLVED_ANNOTATION'),body);
 }
 const valid=await extract(imports+'@task(target="decorator_uses_outer_scope")\ndef f[task, T: Annotated](x: Annotated[int, PreferMemory("ram")]): pass\n');
 assert.deepEqual(valid.declarations.map(d=>({...d.intent})),[{target_role:'decorator_uses_outer_scope'},{memory_role:'ram'}]);
 assert.deepEqual(valid.diagnostics,[]);
});
