import sys

def modify_lib():
    with open('src/audio-worklets/pcm-player.ts', 'r', encoding='utf-8') as f:
        content = f.read()

    content = content.replace("this.sharedPointers = new Uint32Array(this.sharedBuffer, 0, 16); // 4 * 16 = 64 bytes header", "this.sharedPointers = new Uint32Array(this.sharedBuffer, 0, 64);")
    content = content.replace("this.sharedPayload = new Uint8Array(this.sharedBuffer, 64);", "this.sharedPayload = new Uint8Array(this.sharedBuffer, 256);")
    content = content.replace("this.idxReadTail = 1;", "this.idxReadTail = 16;")

    with open('src/audio-worklets/pcm-player.ts', 'w', encoding='utf-8') as f:
        f.write(content)

if __name__ == '__main__':
    modify_lib()
