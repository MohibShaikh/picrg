#!/usr/bin/env node
// Runs the picrg program from the package that matches this computer.
const { spawnSync } = require('node:child_process')

const name = `picrg-${process.platform}-${process.arch}`
const exe = process.platform === 'win32' ? 'picrg.exe' : 'picrg'
let program
try {
  program = require.resolve(`${name}/${exe}`)
} catch {
  console.error(`picrg: no build for ${process.platform}-${process.arch} was installed.
If npm skipped optional packages, reinstall without --omit=optional.
Supported computers: https://github.com/MohibShaikh/picrg#install`)
  process.exit(2)
}
const result = spawnSync(program, process.argv.slice(2), { stdio: 'inherit' })
if (result.error) {
  console.error(`picrg: ${result.error.message}`)
  process.exit(2)
}
if (result.signal) process.kill(process.pid, result.signal)
process.exit(result.status)
