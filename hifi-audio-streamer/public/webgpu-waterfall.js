class WebGPUWaterfall {
    constructor() {
        this.device = null;
        this.context = null;
        this.pipeline = null;
        this.bindGroup = null;
        this.freqBuffer = null;
        this.uniformBuffer = null;
        
        this.historySize = 60; // 60 rows of depth
        this.freqBins = 256;
        this.historyData = new Float32Array(this.historySize * this.freqBins);
        this.headIndex = 0;
    }

    async init(canvas) {
        if (!navigator.gpu) {
            throw new Error("WebGPU not supported on this browser.");
        }
        
        const adapter = await navigator.gpu.requestAdapter({ powerPreference: "high-performance" });
        if (!adapter) {
            throw new Error("No appropriate GPU adapter found.");
        }
        
        this.device = await adapter.requestDevice();
        this.context = canvas.getContext("webgpu");
        
        const presentationFormat = navigator.gpu.getPreferredCanvasFormat();
        this.context.configure({
            device: this.device,
            format: presentationFormat,
            alphaMode: "premultiplied",
        });

        // The WGSL Shader for the 3D Waterfall
        const shaderModule = this.device.createShaderModule({
            label: "Waterfall Shaders",
            code: `
                struct Uniforms {
                    gridSize: vec2f,
                    headIndex: f32,
                    padding: f32,
                    colorPrim: vec4f,
                    colorSec: vec4f,
                    colorAcc: vec4f,
                };

                @group(0) @binding(0) var<uniform> uniforms: Uniforms;
                @group(0) @binding(1) var<storage, read> freqHistory: array<f32>;

                struct VertexOut {
                    @builtin(position) position: vec4f,
                    @location(0) color: vec4f,
                };

                // Helper to map color based on height/amplitude
                fn getColor(amp: f32, depthRaw: f32) -> vec4f {
                    let depth = 1.0 - (depthRaw / uniforms.gridSize.y);
                    var col = mix(uniforms.colorSec, uniforms.colorPrim, amp);
                    if (amp > 0.6) {
                        col = mix(uniforms.colorPrim, uniforms.colorAcc, (amp - 0.6) * 2.5);
                    }
                    // Fade out in the distance (depth)
                    col.a = col.a * depth * clamp(amp * 1.5, 0.1, 1.0);
                    return col;
                }

                @vertex
                fn vertexMain(@builtin(vertex_index) VertexIndex: u32) -> VertexOut {
                    // Draw a grid of triangles. 6 vertices per quad.
                    let cols = u32(uniforms.gridSize.x);
                    let rows = u32(uniforms.gridSize.y);
                    
                    let quadIndex = VertexIndex / 6u;
                    let xQuad = quadIndex % cols;
                    let yQuad = quadIndex / cols;

                    // Vertices of the quad:
                    // 0: (x, y)
                    // 1: (x+1, y)
                    // 2: (x, y+1)
                    // 3: (x+1, y+1)
                    // Indexing mapping: 0, 1, 2, 2, 1, 3
                    
                    var dx = 0u; var dy = 0u;
                    let vMod = VertexIndex % 6u;
                    if (vMod == 1u || vMod == 4u || vMod == 5u) { dx = 1u; }
                    if (vMod == 2u || vMod == 3u || vMod == 5u) { dy = 1u; }
                    
                    let bx = xQuad + dx;
                    let by = yQuad + dy;

                    // Calculate circular buffer row index
                    let histRow = (u32(uniforms.headIndex) + by) % rows;
                    let bufIndex = histRow * cols + bx;
                    
                    var amp = 0.0;
                    if (bx < cols && by < rows) {
                        amp = freqHistory[bufIndex];
                    }

                    // Map grid coordinates to NDC space (-1 to +1)
                    // Add perspective effect manually by converging X at distance
                    let depthF = f32(by) / f32(rows);
                    let perspective = 1.0 - (depthF * 0.4); 
                    
                    let nx = ((f32(bx) / f32(cols)) * 2.0 - 1.0) * perspective;
                    // Y maps from top (0) to bottom (rows). Bottom is closer.
                    let ny = 1.0 - (f32(by) / f32(rows)) * 2.0 - 0.2; // Push down slightly
                    
                    // Height (amplitude) offsets Y upward (which is +Y in NDC)
                    let finalY = ny + amp * 0.6;
                    
                    var out: VertexOut;
                    out.position = vec4f(nx, finalY, depthF * 0.5, 1.0);
                    out.color = getColor(amp, f32(by));
                    return out;
                }

                @fragment
                fn fragmentMain(@location(0) color: vec4f) -> @location(0) vec4f {
                    return color;
                }
            `
        });

        this.pipeline = this.device.createRenderPipeline({
            label: "Waterfall Pipeline",
            layout: "auto",
            vertex: {
                module: shaderModule,
                entryPoint: "vertexMain",
            },
            fragment: {
                module: shaderModule,
                entryPoint: "fragmentMain",
                targets: [{
                    format: presentationFormat,
                    blend: {
                        color: {
                            srcFactor: 'src-alpha',
                            dstFactor: 'one-minus-src-alpha',
                            operation: 'add',
                        },
                        alpha: {
                            srcFactor: 'one',
                            dstFactor: 'one-minus-src-alpha',
                            operation: 'add',
                        },
                    },
                }],
            },
            primitive: {
                topology: "triangle-list",
            },
        });

        // Buffer for uniform data (gridSize, headIndex, etc)
        // 2 floats gridSize, 1 float headIndex, 1 float padding, 4 floats prim, 4 floats sec, 4 floats acc = 16 floats (64 bytes)
        this.uniformBuffer = this.device.createBuffer({
            size: 64,
            usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
        });

        // Storage buffer for frequency history
        this.freqBuffer = this.device.createBuffer({
            size: this.historySize * this.freqBins * 4,
            usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
        });

        this.bindGroup = this.device.createBindGroup({
            layout: this.pipeline.getBindGroupLayout(0),
            entries: [
                { binding: 0, resource: { buffer: this.uniformBuffer } },
                { binding: 1, resource: { buffer: this.freqBuffer } },
            ],
        });
        
        console.log("✔ WebGPU 3D Waterfall Initialized Successfully");
    }

    pushData(freqData) {
        // Decrement head index (circular buffer moves backwards)
        this.headIndex = (this.headIndex - 1 + this.historySize) % this.historySize;
        
        // Copy new row into history block
        const rowOffset = this.headIndex * this.freqBins;
        for (let i = 0; i < this.freqBins; i++) {
            this.historyData[rowOffset + i] = freqData[i] / 255.0;
        }

        // Write row to GPU
        this.device.queue.writeBuffer(
            this.freqBuffer,
            rowOffset * 4,
            this.historyData.buffer,
            rowOffset * 4,
            this.freqBins * 4
        );
    }

    hexToVec4(hex) {
        const h = hex.replace('#', '');
        const r = parseInt(h.substring(0, 2), 16) / 255.0;
        const g = parseInt(h.substring(2, 4), 16) / 255.0;
        const b = parseInt(h.substring(4, 6), 16) / 255.0;
        return [r, g, b, 1.0];
    }

    render(colors) {
        if (!this.device || !this.context) return;
        
        // Update uniforms
        const uniforms = new Float32Array([
            this.freqBins, this.historySize, // gridSize
            this.headIndex, 0.0,             // headIndex, padding
            ...this.hexToVec4(colors.primary),
            ...this.hexToVec4(colors.secondary),
            ...this.hexToVec4(colors.accent)
        ]);
        this.device.queue.writeBuffer(this.uniformBuffer, 0, uniforms);

        const commandEncoder = this.device.createCommandEncoder();
        const textureView = this.context.getCurrentTexture().createView();
        
        const renderPass = commandEncoder.beginRenderPass({
            colorAttachments: [{
                view: textureView,
                clearValue: { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }, // Transparent background
                loadOp: "clear",
                storeOp: "store",
            }],
        });
        
        renderPass.setPipeline(this.pipeline);
        renderPass.setBindGroup(0, this.bindGroup);
        // Draw Quads: (cols - 1) * (rows - 1) quads * 6 vertices
        const vertexCount = (this.freqBins - 1) * (this.historySize - 1) * 6;
        renderPass.draw(vertexCount);
        renderPass.end();
        
        this.device.queue.submit([commandEncoder.finish()]);
    }
}
