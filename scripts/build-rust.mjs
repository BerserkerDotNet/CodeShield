import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, copyFileSync, cpSync, writeFileSync, rmSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const worker = join(root, 'rust-worker');
const bin = join(worker, 'bin');
const runtimes = ['win-x64', 'win-arm64', 'linux-x64', 'linux-arm64', 'osx-x64', 'osx-arm64'];
const filename = rid => `codeshield-rust-worker${rid.startsWith('win-') ? '.exe' : ''}`;
const run = (program, args, options = {}) => {
    const output = execFileSync(program, args, { cwd: worker, encoding: 'utf8', ...options });
    return typeof output === 'string' ? output.trim() : '';
};

function verify(rid) {
    const directory = join(bin, rid);
    const executable = join(directory, filename(rid));
    const bytes = readFileSync(executable);
    const arm = rid.endsWith('-arm64');
    let valid;
    if (rid.startsWith('win-')) {
        const pe = bytes.readUInt32LE(0x3c);
        valid = bytes.toString('ascii', 0, 2) === 'MZ' && bytes.readUInt16LE(pe + 4) === (arm ? 0xaa64 : 0x8664);
    } else if (rid.startsWith('linux-')) {
        valid = bytes.subarray(0, 4).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46])) && bytes.readUInt16LE(18) === (arm ? 183 : 62);
    } else {
        valid = bytes.readUInt32LE(0) === 0xfeedfacf && bytes.readUInt32LE(4) === (arm ? 0x100000c : 0x1000007);
    }
    if (!valid) throw new Error(`Helper architecture does not match ${rid}: ${executable}`);
    const manifest = JSON.parse(readFileSync(join(directory, 'manifest.json'), 'utf8'));
    if (manifest.rustWorkerProtocol !== '1' || manifest.rustWorkerRuntime !== rid ||
        !existsSync(join(directory, 'licenses', 'rust', 'COPYRIGHT-library.html'))) {
        throw new Error(`Incomplete helper protocol, identity or notices for ${rid}`);
    }
}

if (process.argv.includes('--verify-universal')) {
    for (const rid of runtimes) verify(rid);
    console.log('Verified all six native Rust helper payloads.');
} else {
    const os = { win32: 'win', linux: 'linux', darwin: 'osx' }[process.platform];
    const rid = `${os}-${process.arch}`;
    if (!runtimes.includes(rid)) throw new Error(`Unsupported producer platform ${rid}`);
    run('cargo', ['build', '--release', '--locked', '--target-dir', join(worker, 'target')], { stdio: 'inherit' });
    const executable = join(worker, 'target', 'release', filename(rid));
    const versions = JSON.parse(run(executable, [], { input: '{"protocol":1,"command":"version"}' }));
    if (versions.rustWorkerRuntime !== rid || versions.rustWorkerProtocol !== '1') throw new Error('Helper handshake does not match this producer');
    const destination = join(bin, rid);
    mkdirSync(destination, { recursive: true });
    copyFileSync(executable, join(destination, filename(rid)));
    writeFileSync(join(destination, 'manifest.json'), JSON.stringify(versions, null, 2) + '\n');
    const host = run('rustc', ['-vV']).split(/\r?\n/).find(line => line.startsWith('host: '))?.slice(6);
    if (!host) throw new Error('rustc did not report its host');
    const metadata = JSON.parse(run('cargo', ['metadata', '--locked', '--format-version', '1', '--filter-platform', host]));
    const graph = new Map(metadata.resolve.nodes.map(node => [node.id, node]));
    const selected = new Set();
    const pending = [metadata.resolve.root];
    while (pending.length) {
        const id = pending.pop();
        if (selected.has(id)) continue;
        selected.add(id);
        for (const dependency of graph.get(id).deps) {
            if (dependency.dep_kinds.some(kind => kind.kind !== 'dev')) pending.push(dependency.pkg);
        }
    }
    rmSync(join(destination, 'licenses'), { recursive: true, force: true });
    for (const dependency of metadata.packages.filter(p => p.source && selected.has(p.id))) {
        const source = dirname(dependency.manifest_path);
        const notices = readdirSync(source, { withFileTypes: true })
            .filter(entry => entry.isFile() && /licen[sc]e|copying|notice|copyright/i.test(entry.name)).map(entry => entry.name);
        if (dependency.license_file && !notices.includes(dependency.license_file)) notices.push(dependency.license_file);
        const target = join(destination, 'licenses', `${dependency.name}-${dependency.version}`);
        mkdirSync(target, { recursive: true });
        if (notices.length === 0 && dependency.name === 'ra-ap-rustc_lexer' && dependency.version === '0.100.0' &&
            dependency.license === 'MIT / Apache-2.0' && dependency.repository === 'https://github.com/rust-lang/rust') {
            // This published Rust-project crate declares a dual license but omits license files from its archive.
            copyFileSync(join(root, 'licenses', 'Apache-2.0.txt'), join(target, 'LICENSE-APACHE'));
            writeFileSync(join(target, 'NOTICE'), 'ra-ap-rustc_lexer 0.100.0\nThe Rust Project Developers\nhttps://github.com/rust-lang/rust\nRedistributed under its declared Apache-2.0 license option.\n');
            continue;
        }
        if (notices.length === 0) throw new Error(`No redistribution notice found for ${dependency.name} ${dependency.version}`);
        for (const notice of notices) copyFileSync(join(source, notice), join(target, notice.replaceAll(/[\\/]/g, '_')));
    }
    const rust = join(run('rustc', ['--print', 'sysroot']), 'share', 'doc', 'rust');
    const rustNotices = join(destination, 'licenses', 'rust');
    mkdirSync(rustNotices, { recursive: true });
    copyFileSync(join(rust, 'COPYRIGHT-library.html'), join(rustNotices, 'COPYRIGHT-library.html'));
    cpSync(join(rust, 'licenses'), join(rustNotices, 'licenses'), { recursive: true });
    verify(rid);
    console.log(`Staged CodeShield helper only: ${rid}. No Rust toolchain is bundled.`);
}
