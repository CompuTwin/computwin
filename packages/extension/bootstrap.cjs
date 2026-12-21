// Keep VS Code's CommonJS API entry point while loading our ESM workspace code.
const vscode = require("vscode");
let implementation;
exports.activate = async context => (await (implementation ??= import("./build/extension.js"))).activate(vscode, context);
exports.deactivate = async () => (await implementation)?.deactivate();
