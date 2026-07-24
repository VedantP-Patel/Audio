const fs = require('fs');
for (let file of ['src/main-broadcaster.ts', 'src/main-receiver.ts']) {
    let code = fs.readFileSync(file, 'utf8');
    code = code.replace(/window\.(\w+) = \1 \|\| null;/g, "window.$1 = typeof $1 !== 'undefined' ? $1 : null;");
    fs.writeFileSync(file, code);
}
console.log("Fixed ReferenceErrors!");
