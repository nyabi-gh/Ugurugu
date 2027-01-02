// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2027 Nyabi (nyabi-gh)

const assert = require('node:assert/strict')
const { createHash, generateKeyPairSync, verify } = require('node:crypto')
const { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } = require('node:fs')
const { tmpdir } = require('node:os')
const { join } = require('node:path')
const test = require('node:test')
const { signUpdates } = require('./sign-updates.js')

function fixture(t)
{
  const dir = mkdtempSync(join(tmpdir(), 'ugurugu-sign-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  const encoded = privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64')
  const trusted = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64')
  const lists = new Map()
  for (const channel of ['win-x64', 'osx-arm64', 'linux-x64'])
  {
    const asset = {
      PackageId: 'Ugurugu3', Version: '3.2.1', Type: 'Full',
      FileName: `Ugurugu3-3.2.1-${channel}-full.nupkg`,
      Size: channel.length,
      SHA256: createHash('sha256').update(channel).digest('hex').toUpperCase(),
    }
    writeFileSync(join(dir, asset.FileName), channel)
    writeFileSync(join(dir, `releases.${channel}.json`), JSON.stringify({ Assets: [asset] }))
    lists.set(channel, asset)
  }
  return { dir, encoded, publicKey, trusted, lists }
}

test('each package has a signature that Ugurugu can check against the list', t =>
{
  const { dir, encoded, publicKey, trusted, lists } = fixture(t)
  signUpdates(dir, 'v3.2.1', encoded, trusted)
  for (const [channel, asset] of lists)
  {
    const signature = Buffer.from(readFileSync(join(dir, asset.FileName + '.sig'), 'utf8'), 'base64')
    const text = `Ugurugu update v1\nchannel: ${channel}\nversion: 3.2.1\nfile: ${asset.FileName}\nsha256: ${asset.SHA256.toLowerCase()}\n`
    assert.equal(verify(null, Buffer.from(text), publicKey, signature), true)
    assert.equal(verify(null, Buffer.from(text.replace(channel, 'other')), publicKey, signature), false)
  }
})

test('only the expected key, tag and three channel lists are accepted', t =>
{
  const { dir, encoded, trusted } = fixture(t)
  assert.throws(() => signUpdates(dir, 'v3.2.1', encoded, fixture(t).trusted), /Signing key/)
  assert.throws(() => signUpdates(dir, 'main', encoded, trusted), /tag/)
  assert.throws(() => signUpdates(dir, 'v3.2.2', encoded, trusted), /Expected only/)
  writeFileSync(join(dir, 'releases.extra.json'), '{}')
  assert.throws(() => signUpdates(dir, 'v3.2.1', encoded, trusted), /one list/)
  assert.equal(readdirSync(dir).some(name => name.endsWith('.sig')), false)
})

test('a bad last channel leaves all channels unsigned', t =>
{
  const { dir, encoded, trusted, lists } = fixture(t)
  const asset = lists.get('win-x64')
  for (const change of [
    { PackageId: 'Other' }, { Type: 'Delta' }, { Version: '3.2.0' },
    { FileName: lists.get('linux-x64').FileName }, { FileName: '../package' },
    { Size: 1 }, { SHA256: '0'.repeat(64) },
  ])
  {
    writeFileSync(join(dir, 'releases.win-x64.json'), JSON.stringify({ Assets: [{ ...asset, ...change }] }))
    assert.throws(() => signUpdates(dir, 'v3.2.1', encoded, trusted), /Expected only|mismatch/)
    assert.equal(readdirSync(dir).some(name => name.endsWith('.sig')), false)
  }
})
