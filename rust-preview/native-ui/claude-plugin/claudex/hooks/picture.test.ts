import { expect, test } from 'claude-code/testing'

const FOLDER = 'C:\\Users\\me\\.claudex\\claude-relay\\images\\d05a7aae-eb11-415f-b6e5-6003e08035cf'
const SENT = `# Files mentioned by the user:

## anh-1.jpg: ${FOLDER}\\anh-1.jpg

## ghi chú.txt: C:\\Users\\me\\ghi chú.txt

## My request:
xem giúp mình`
const ROW = { plugin: 'claudex', surface: 'desktop', component: 'UserMessage' } as const
// 1×2, enough to be drawn.
const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC'

test('a picture sent along is shown under the words, and no path', async ($: any, on: any) => {
  const read: string[] = []
  on('fs.read', (_: any, e: any) => {
    read.push(e.path)
    return { value: { base64: PNG } }
  })
  const ui = await $.ui.mount({ ...ROW, props: { text: SENT } })
  const drawn = JSON.stringify(await ui.find({ type: 'Image' }))
  expect(read.length).toBe(1)
  expect(read[0].replaceAll('\\', '/')).toMatch(/images\/d05a7aae[^/]*\/nho-1\.png$/)
  expect(drawn).toMatch(/anh-1\.jpg/)
  expect(JSON.stringify(await ui.find({ type: 'Text' }))).toMatch(/ghi chú\.txt/)
  await ui.unmount()
})
