const { test, expect } = require('bun:test');
const { readFileSync } = require('node:fs');
const { plan } = require('../../scripts/release/plan');

const push = tag => ({ EVENT: 'push', REF: `refs/tags/${tag}`, REF_NAME: tag });

test('only verified stable builds can publish', () => {
    const workflow = Bun.YAML.parse(readFileSync('.github/workflows/desktop-release.yml', 'utf8'));
    expect(workflow.on).toEqual({ push: { tags: [
        'v[0-9]+.[0-9]+.[0-9]+', 'v[0-9]+.[0-9]+.[0-9]+-rc.[0-9]+',
        '!v0[0-9]+.*.*', '!v*.0[0-9]+.*', '!v*.*.0[0-9]+', '!v*.*.0[0-9]+-rc.*', '!v*.*.*-rc.0[0-9]+',
    ] } });
    expect(workflow.jobs.prepare.if).toBe('github.event.created && !github.event.deleted');
    const { prepare, native, verify, publish } = workflow.jobs;
    expect(publish.if).toBe("needs.prepare.outputs.channel == 'stable' && !contains(github.ref_name, '-')");
    expect(publish.needs).toEqual(['prepare', 'verify']);
    expect(JSON.stringify([prepare, native, verify])).not.toContain('secrets.SPACES_');
    expect(JSON.stringify(verify)).toContain('--dry-run');
    const build = native.steps.find(step => step.name === 'Native signed build');
    expect(build.env.WINDOWS_AUTHENTICODE).toContain("matrix.platform == 'windows' && needs.prepare.outputs.channel == 'stable' && 'true' || 'false'");
    expect(verify.needs).toEqual(['prepare', 'native']);
});

test('release versions come from the pushed tag', () => {
    for (const tag of ['v0.1.5', 'v1.0.0', 'v12.34.567']) {
        expect(plan(push(tag))).toEqual({ tag, version: tag.slice(1), channel: 'stable' });
    }
});

test('numbered release candidates are build-only', () => {
    expect(plan(push('v0.1.5-rc.16'))).toEqual({ tag:'v0.1.5-rc.16', version:'0.1.5-rc.16', channel:'candidate' });
});

test('reject unsupported prereleases, malformed tags, branches, and manual runs before stamping', () => {
    for (const tag of ['v0.1.5-rc.016', 'v1.0.0-rc.', 'v1.2.3-beta', 'v1.2.3+build', 'v1.2', '1.2.3',
        'v01.2.3', 'v1.02.3', 'v1.2.03', 'v1x2x3', 'v1.2.3.4']) {
        expect(() => plan(push(tag))).toThrow('stable tag');
    }
    const event = push('v1.2.3');
    expect(() => plan({ ...event, REF: 'refs/heads/v1.2.3' })).toThrow('stable tag');
    expect(() => plan({ ...event, EVENT: 'workflow_dispatch' })).toThrow('stable tag');
    expect(() => plan({ ...event, REF_NAME: 'v1.2.4' })).toThrow('stable tag');
});

test('candidate uploads require a verified tagged run and cannot promote stable', () => {
    const workflow = Bun.YAML.parse(readFileSync('.github/workflows/desktop-candidate.yml', 'utf8'));
    const steps = workflow.jobs.stage.steps;
    expect(workflow.permissions).toEqual({ actions:'read', contents:'read' });
    expect(workflow.on.workflow_run.workflows).toEqual(['Vulcan Studio release']);
    expect(steps[1].run).toContain('git merge-base --is-ancestor');
    expect(steps[1].run).toContain('.conclusion == "success"');
    expect(steps.at(-2).run).toContain('--candidate --dry-run');
    expect(steps.at(-1).run).toEndWith('--candidate');
    expect(JSON.stringify(steps)).not.toContain('--latest');
});
