#!/usr/bin/env node
/**
 * Bumps the version in Cargo.toml and Cargo.lock and commits it. The release
 * itself is run by hand: `gh workflow run release.yml --ref <branch>`.
 *
 *   node scripts/release.js patch            0.4.0 -> 0.4.1
 *   node scripts/release.js minor            0.4.0 -> 0.5.0
 *   node scripts/release.js major            0.4.0 -> 1.0.0
 *   node scripts/release.js 0.5.0-beta.1     an exact version
 *
 * Flags:
 *   --dry-run   show what would change, write nothing
 *   --no-git    only edit the files; don't commit
 *   --push      also push this branch
 */
import { readFileSync, writeFileSync } from 'node:fs';
import { execSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const SEMVER = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/;

const args = process.argv.slice(2);
const flags = new Set(args.filter((a) => a.startsWith('--')));
const bump = args.find((a) => !a.startsWith('--'));
const dryRun = flags.has('--dry-run');
const noGit = flags.has('--no-git');
const push = flags.has('--push');

function fail(msg) {
  console.error(`\x1b[31m✗\x1b[0m ${msg}`);
  process.exit(1);
}

function git(cmd, opts = {}) {
  return (execSync(`git ${cmd}`, { cwd: root, encoding: 'utf8', ...opts }) ?? '').trim();
}

if (!bump) {
  fail('Usage: node scripts/release.js <patch|minor|major|x.y.z> [--dry-run] [--no-git] [--push]');
}

// Every crate takes the workspace's version (`version.workspace = true`);
// Cargo.lock follows it through `cargo update --workspace` below. Edited in
// place so the file keeps its formatting.
const MANIFEST = join(root, 'Cargo.toml');
const PATTERN = /^(\[workspace\.package\]\nversion\s*=\s*")([^"]+)(")/m;

const text = readFileSync(MANIFEST, 'utf8');
const current = text.match(PATTERN)?.[2];
if (!current) fail("Couldn't find the version in Cargo.toml");

function nextVersion(from, how) {
  if (SEMVER.test(how)) return how;
  const m = from.match(SEMVER);
  if (!m) fail(`Current version ${from} isn't valid semver`);
  let [major, minor, patch] = m.slice(1, 4).map(Number);
  const pre = m[4];
  switch (how) {
    case 'major':
      return `${major + 1}.0.0`;
    case 'minor':
      return `${major}.${minor + 1}.0`;
    case 'patch':
      // 0.4.0-beta.1 -> 0.4.0: finishing a prerelease ships it.
      return pre ? `${major}.${minor}.${patch}` : `${major}.${minor}.${patch + 1}`;
    default:
      fail(`"${how}" isn't patch, minor, major or a version like 1.2.3`);
  }
}

function compare(a, b) {
  const pa = a.match(SEMVER);
  const pb = b.match(SEMVER);
  for (let i = 1; i <= 3; i++) {
    if (+pa[i] !== +pb[i]) return +pa[i] - +pb[i];
  }
  if (pa[4] && !pb[4]) return -1;
  if (!pa[4] && pb[4]) return 1;
  return (pa[4] ?? '').localeCompare(pb[4] ?? '', undefined, { numeric: true });
}

const next = nextVersion(current, bump);
// The updater only installs versions higher than the running one.
if (compare(next, current) <= 0) {
  fail(`${next} isn't newer than ${current}; installed apps would never update to it`);
}

if (!noGit && !dryRun) {
  const dirty = git('status --porcelain');
  if (dirty) fail(`Working tree has uncommitted changes. Commit or stash them first:\n${dirty}`);
  const tag = `app-v${next}`;
  if (git(`tag --list ${tag}`)) fail(`Tag ${tag} already exists`);
}

console.log(`${dryRun ? '[dry run] ' : ''}${current} → \x1b[32m${next}\x1b[0m`);
if (!dryRun) writeFileSync(MANIFEST, text.replace(PATTERN, `$1${next}$3`));

if (dryRun) process.exit(0);

// The crates' versions in Cargo.lock, without touching their dependencies.
execSync('cargo update --workspace --offline', { cwd: root, stdio: 'inherit' });
console.log('  Cargo.lock');

if (noGit) process.exit(0);

git('add Cargo.toml Cargo.lock');
git(`commit -m "Bump version to ${next}"`, { stdio: 'inherit' });
console.log(`\x1b[32m✓\x1b[0m Committed "Bump version to ${next}"`);

const branch = git('rev-parse --abbrev-ref HEAD');
if (push) git(`push origin ${branch}`, { stdio: 'inherit' });
else console.log(`\nTo publish the commit: git push origin ${branch}`);
console.log(`Then build the release: gh workflow run release.yml --ref ${branch}`);
