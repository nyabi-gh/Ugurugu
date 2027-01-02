// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2027 Nyabi (nyabi-gh)

const { createHash, createPrivateKey, createPublicKey, sign, verify } = require('node:crypto')
const { readFileSync, readdirSync, writeFileSync } = require('node:fs')
const { join } = require('node:path')

const channels = ['linux-x64', 'osx-arm64', 'win-x64']

function signUpdates(directory, tag, encodedKey, trusted)
{
  if (!/^v3\.\d+\.\d+$/.test(tag))
    throw new Error('Expected a v3 release tag')
  const version = tag.slice(1)
  const key = createPrivateKey({ key: Buffer.from(encodedKey, 'base64'), format: 'der', type: 'pkcs8' })
  const publicKey = createPublicKey(key)
  if (key.asymmetricKeyType !== 'ed25519'
      || publicKey.export({ format: 'jwk' }).x !== Buffer.from(trusted.trim(), 'base64').toString('base64url'))
    throw new Error('Signing key does not match the public key in Ugurugu')

  const files = readdirSync(directory)
  if (files.filter(name => /^releases\..*\.json$/.test(name)).length !== channels.length
      || files.filter(name => name.endsWith('.nupkg')).length !== channels.length)
    throw new Error('Expected one list and package for each platform')

  const signatures = new Map()
  for (const channel of channels)
  {
    const list = JSON.parse(readFileSync(join(directory, `releases.${channel}.json`), 'utf8'))
    const name = `Ugurugu3-${version}-${channel}-full.nupkg`
    const [asset] = list.Assets
    if (list.Assets.length !== 1 || asset.PackageId !== 'Ugurugu3' || asset.Type !== 'Full'
        || asset.Version !== version || asset.FileName !== name)
      throw new Error(`Expected only ${name} in the ${channel} list`)

    const bytes = readFileSync(join(directory, name))
    const hash = createHash('sha256').update(bytes).digest('hex')
    if (bytes.length !== asset.Size || hash !== asset.SHA256.toLowerCase())
      throw new Error(`Size or SHA-256 mismatch for ${name}`)

    const payload = Buffer.from(`Ugurugu update v1\nchannel: ${channel}\nversion: ${version}\nfile: ${name}\nsha256: ${hash}\n`)
    const signature = sign(null, payload, key)
    if (!verify(null, payload, publicKey, signature))
      throw new Error(`Cannot verify the signature for ${name}`)
    signatures.set(`${name}.sig`, signature.toString('base64'))
  }

  for (const [name, signature] of signatures)
    writeFileSync(join(directory, name), signature + '\n', { flag: 'wx' })
}

if (require.main === module)
{
  const trusted = readFileSync(join(__dirname, '../../apps/ugurugu/src/update-key.txt'), 'utf8')
  signUpdates(process.argv[2], process.env.GITHUB_REF_NAME, process.env.UGURUGU_UPDATE_SIGNING_KEY, trusted)
}

module.exports = { signUpdates }
