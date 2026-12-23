// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.
const vscode = require('vscode');
const fs = require('node:fs/promises');
const path = require('node:path');
const assert = require('node:assert/strict');

const labelOf = item => typeof item.label === 'string' ? item.label : item.label.label;
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

async function setSample(editor, marked) {
    await vscode.commands.executeCommand('leaveSnippet');
    const [before, after] = marked.split('@@cursor@@');
    const doc = editor.document;
    const text = s => s.replace(/\r\n/g, '\n');
    const ok = await editor.edit(builder => builder.replace(
        new vscode.Range(new vscode.Position(0, 0), doc.positionAt(doc.getText().length)),
        text(before) + text(after)));
    assert.ok(ok, 'Could not set the fixture text');
    const lines = text(before).split('\n');
    const pos = new vscode.Position(lines.length - 1, lines.at(-1).length);
    editor.selection = new vscode.Selection(pos, pos);
    return pos;
}

async function complete(editor, pos) {
    const list = await vscode.commands.executeCommand(
        'vscode.executeCompletionItemProvider', editor.document.uri, pos, undefined, 64);
    return list?.items ?? [];
}

async function testLanguage(root, spec, lang, row) {
    const id = lang === 'json' ? 'vscode.json-language-features' : 'redhat.vscode-yaml';
    const ext = vscode.extensions.getExtension(id);
    if (!ext) throw Error(`Missing ${id}`);
    row.provider = `${id}@${ext.packageJSON.version}`;
    await ext.activate();
    const doc = await vscode.workspace.openTextDocument(path.join(root, `${spec.id}.${lang}`));
    assert.equal(doc.languageId, lang);
    const editor = await vscode.window.showTextDocument(doc);
    const control = await setSample(editor, spec[lang].readiness);
    const deadline = Date.now() + 20000;
    for (;;) {
        const labels = (await complete(editor, control)).map(labelOf);
        if (labels.includes(spec[lang].readyLabel)) break;
        if (Date.now() >= deadline) {
            const diagnostics = vscode.languages.getDiagnostics(doc.uri).map(d => d.message);
            throw Error(`Readiness control "${spec[lang].readyLabel}" missing; offered ${JSON.stringify(labels.slice(0,12))}; diagnostics ${JSON.stringify(diagnostics.slice(0,3))}`);
        }
        await pause(200);
    }

    row.outcome = 'Failed';
    for (const [index, run] of spec.runs.entries()) {
        const pos = await setSample(editor, spec[lang].sample);
        const items = await complete(editor, pos);
        const hits = items.filter(x => labelOf(x).trim() === spec.label.trim());
        assert.equal(hits.length, 1, `Expected one "${spec.label.trim()}"; offered: ${items.map(labelOf).join(', ')}`);
        const item = hits[0];
        const snippet = item.textEdit?.newText ?? item.insertText;
        assert.ok(snippet instanceof vscode.SnippetString, 'Provider did not return a snippet edit');
        // An isolated editor profile still shares the OS clipboard. Never insert it into a report.
        if (/\$\{?CLIPBOARD\b/.test(snippet.value)) {
            row.outcome = 'NotTested';
            throw Error('Clipboard-dependent completion: use an explicitly controlled manual review');
        }
        if (spec.choiceToken) assert.ok(snippet.value.includes(spec.choiceToken), `Missing choice ${spec.choiceToken}`);
        const description = typeof item.documentation === 'string' ? item.documentation : item.documentation?.value;
        if (spec.documentation && !description?.includes(spec.documentation.trim())) {
            throw Error('Completion did not expose the authored description');
        }
        const range = item.textEdit?.range ?? item.range?.replacing ?? item.range;
        assert.ok(range instanceof vscode.Range && range.contains(pos), 'No replacement range at the requested cursor');
        if (item.additionalTextEdits?.length || item.command) {
            row.outcome = 'NotTested';
            throw Error('Completion needs additional edits or a command; review manually');
        }
        const prefix = doc.getText().slice(0, doc.offsetAt(range.start));
        const suffix = doc.getText().slice(doc.offsetAt(range.end));
        assert.ok(!doc.getText(range).trim(), 'Insertion would replace existing non-whitespace content');
        assert.ok(await editor.insertSnippet(snippet, range), 'Editor refused the returned edit');
        for (const tab of run.tabs) {
            assert.deepEqual(editor.selections.map(s => doc.getText(s)), Array(editor.selections.length).fill(tab.selected));
            if (Object.hasOwn(tab, 'type')) await vscode.commands.executeCommand('type', {text: tab.type});
            await vscode.commands.executeCommand('jumpToNextSnippetPlaceholder');
        }
        assert.ok(editor.selection.isEmpty, 'Unexpected additional selected placeholder');
        const result = doc.getText();
        assert.ok(result.startsWith(prefix) && result.endsWith(suffix), 'Text outside the edit was not preserved');
        row.runs.push({index, text: result, label: labelOf(item), range: [range.start, range.end]});
    }
    row.outcome = 'Passed';
}

exports.run = async () => {
    const root = vscode.workspace.workspaceFolders[0].uri.fsPath;
    const spec = JSON.parse(await fs.readFile(process.env.DSC_SNIPPET_CASE, 'utf8'));
    const report = {vscode: vscode.version, languages: {}};
    for (const lang of ['json', 'yaml']) {
        const row = report.languages[lang] = {outcome: 'NotTested', runs: []};
        try { await testLanguage(root, spec, lang, row); }
        catch (error) { row.detail = error.message; }
    }
    await fs.writeFile(process.env.DSC_SNIPPET_RESULT, JSON.stringify(report), {flag: 'wx'});
};
