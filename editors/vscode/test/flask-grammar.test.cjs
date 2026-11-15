const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { test } = require('node:test');

const root = path.join(__dirname, '..', '..', '..');
const grammar = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'syntaxes', 'flask.tmLanguage.json'), 'utf8'));

function rules(patterns) {
  return patterns.flatMap((pattern) => {
    if (pattern.include) return rules([grammar.repository[pattern.include.slice(1)]]);
    if (pattern.patterns) return rules(pattern.patterns);
    return [{ regex: new RegExp(pattern.match, 'g'), name: pattern.name, captures: pattern.captures ?? {} }];
  });
}

const RULES = rules(grammar.patterns);

function tokenize(line) {
  const tokens = [];
  let at = 0;
  while (at < line.length) {
    let best;
    for (const rule of RULES) {
      rule.regex.lastIndex = at;
      const found = rule.regex.exec(line);
      if (found && found[0].length > 0 && (!best || found.index < best.found.index)) best = { rule, found };
    }
    if (!best) break;
    const { rule, found } = best;
    if (rule.name) tokens.push([found[0], rule.name]);
    for (const [group, capture] of Object.entries(rule.captures)) {
      if (found[group]) tokens.push([found[group], capture.name]);
    }
    at = found.index + found[0].length;
  }
  return tokens;
}

function scopeOf(line, text) {
  return tokenize(line).filter(([t]) => t === text).map(([, scope]) => scope);
}

test('the grammar is registered for mod.flask', () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'package.json'), 'utf8'));
  const entry = manifest.contributes.grammars.find((g) => g.language === 'gin-flask');
  assert.equal(entry.scopeName, grammar.scopeName);
  assert.ok(fs.existsSync(path.join(__dirname, '..', entry.path)));
});

test('sections, keys, strings, versions and comments', () => {
  assert.deepEqual(scopeOf('#settings', '#settings'), ['entity.name.section.gin-flask']);
  assert.deepEqual(scopeOf('#dependencies', '#'), ['punctuation.definition.section.gin-flask']);
  assert.deepEqual(scopeOf('#other', '#other'), ['invalid.illegal.section.gin-flask']);
  assert.deepEqual(scopeOf('module: "app"', 'module'), ['support.type.property-name.gin-flask']);
  assert.deepEqual(scopeOf('module: "app"', '"app"'), ['string.quoted.double.gin-flask']);
  assert.deepEqual(scopeOf("target: 'library'", "'library'"), ['string.quoted.single.gin-flask']);
  assert.deepEqual(scopeOf('version: 0.1.0', '0.1.0'), ['constant.numeric.version.gin-flask']);
  assert.deepEqual(scopeOf('core: "../../core" -- local', '-- local'), ['comment.line.double-dash.gin-flask']);
  assert.deepEqual(scopeOf('authors: ["a", "b"]', '['), ['punctuation.definition.array.begin.gin-flask']);
  assert.deepEqual(tokenize('logging: log@2.0.0').slice(2), [
    ['log', 'entity.name.type.package.gin-flask'],
    ['@', 'punctuation.separator.requirement.gin-flask'],
    ['2.0.0', 'constant.numeric.version.gin-flask'],
  ]);
});

test('a comment marker inside a string stays part of the string', () => {
  assert.deepEqual(tokenize('description: "a -- b" -- note'), [
    ['description', 'support.type.property-name.gin-flask'],
    [':', 'punctuation.separator.key-value.gin-flask'],
    ['"a -- b"', 'string.quoted.double.gin-flask'],
    ['-- note', 'comment.line.double-dash.gin-flask'],
  ]);
  assert.deepEqual(scopeOf("x: 'it\\'s -- here'", "'it\\'s -- here'"), ['string.quoted.single.gin-flask']);
});

test('every manifest in the repository is fully highlighted', () => {
  const manifests = [];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      if (['node_modules', 'target', '.git'].includes(entry.name)) continue;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name === 'mod.flask') manifests.push(full);
    }
  };
  walk(root);
  assert.ok(manifests.length > 0);
  for (const file of manifests) {
    for (const line of fs.readFileSync(file, 'utf8').split(/\r?\n/)) {
      const covered = tokenize(line).filter(([, scope]) => !scope.startsWith('punctuation')).map(([t]) => t).join('');
      const words = line.replace(/\s+/g, '').replace(/[:,\[\]#@]/g, '');
      const seen = covered.replace(/\s+/g, '').replace(/[:,\[\]#@]/g, '');
      assert.equal(seen.length >= words.length, true, `${path.relative(root, file)}: ${line}`);
      assert.ok(!tokenize(line).some(([, scope]) => scope.startsWith('invalid')), `${path.relative(root, file)}: ${line}`);
    }
  }
});
