class WebGLWaterfall {
    constructor() {
        this.canvas = null;
        this.gl = null;
        this.program = null;
        this.history = [];
        this.maxRows = 100;
        this.freqBins = 1024;
        this.positionBuffer = null;
        this.colorBuffer = null;
    }

    async init(canvas) {
        this.canvas = canvas;
        this.gl = canvas.getContext('webgl2', { alpha: false, antialias: true });
        if (!this.gl) throw new Error("WebGL 2 not supported");

        const vsSource = `#version 300 es
            in vec3 aPosition;
            in vec3 aColor;
            out vec3 vColor;
            uniform mat4 uMVPMatrix;
            void main() {
                gl_Position = uMVPMatrix * vec4(aPosition, 1.0);
                vColor = aColor;
            }
        `;

        const fsSource = `#version 300 es
            precision mediump float;
            in vec3 vColor;
            out vec4 fragColor;
            void main() {
                fragColor = vec4(vColor, 1.0);
            }
        `;

        const vertexShader = this.createShader(this.gl.VERTEX_SHADER, vsSource);
        const fragmentShader = this.createShader(this.gl.FRAGMENT_SHADER, fsSource);

        this.program = this.gl.createProgram();
        this.gl.attachShader(this.program, vertexShader);
        this.gl.attachShader(this.program, fragmentShader);
        this.gl.linkProgram(this.program);
        if (!this.gl.getProgramParameter(this.program, this.gl.LINK_STATUS)) {
            throw new Error(this.gl.getProgramInfoLog(this.program));
        }

        this.positionBuffer = this.gl.createBuffer();
        this.colorBuffer = this.gl.createBuffer();
        
        this.gl.enable(this.gl.DEPTH_TEST);
        this.gl.clearColor(0.0, 0.0, 0.0, 0.0);
    }

    createShader(type, source) {
        const shader = this.gl.createShader(type);
        this.gl.shaderSource(shader, source);
        this.gl.compileShader(shader);
        if (!this.gl.getShaderParameter(shader, this.gl.COMPILE_STATUS)) {
            throw new Error(this.gl.getShaderInfoLog(shader));
        }
        return shader;
    }

    pushData(freqDataArray) {
        // Just store standard arrays for the fallback
        this.history.unshift(new Uint8Array(freqDataArray));
        if (this.history.length > this.maxRows) {
            this.history.pop();
        }
    }

    render(colors) {
        if (!this.gl || this.history.length === 0) return;

        this.gl.viewport(0, 0, this.canvas.width, this.canvas.height);
        this.gl.clear(this.gl.COLOR_BUFFER_BIT | this.gl.DEPTH_BUFFER_BIT);

        this.gl.useProgram(this.program);

        // A quick hacky orthographic MVP matrix for the 3D projection
        const mvp = new Float32Array([
            1.0,  0.0,  0.0, 0.0,
            0.0,  0.8, -0.6, 0.0, // Tilt 
            0.0,  0.6,  0.8, 0.0,
            0.0, -0.2,  0.0, 1.0  // Translate Y
        ]);
        const mvpLocation = this.gl.getUniformLocation(this.program, 'uMVPMatrix');
        this.gl.uniformMatrix4fv(mvpLocation, false, mvp);

        if (!this.positions || this.positions.length < this.history.length * this.history[0].length * 6) {
            const maxVertices = this.maxRows * this.history[0].length * 2;
            this.positions = new Float32Array(maxVertices * 3);
            this.vertexColors = new Float32Array(maxVertices * 3);
        }

        let offset = 0;
        for (let row = 0; row < this.history.length - 1; row++) {
            const dataRow = this.history[row];
            const nextRow = this.history[row + 1];
            
            for (let i = 0; i < dataRow.length; i++) {
                const x = (i / dataRow.length) * 2.0 - 1.0;
                
                const z0 = (row / this.maxRows) * 2.0 - 1.0;
                const y0 = (dataRow[i] / 255.0) * 0.5;
                
                const z1 = ((row + 1) / this.maxRows) * 2.0 - 1.0;
                const y1 = (nextRow[i] / 255.0) * 0.5;

                const r0 = dataRow[i] / 255.0;
                const g0 = 0.5;
                const b0 = 1.0 - r0;
                
                const r1 = nextRow[i] / 255.0;
                const g1 = 0.5;
                const b1 = 1.0 - r1;

                this.positions[offset] = x;
                this.positions[offset+1] = y0;
                this.positions[offset+2] = z0;
                
                this.vertexColors[offset] = r0;
                this.vertexColors[offset+1] = g0;
                this.vertexColors[offset+2] = b0;
                
                offset += 3;
                
                this.positions[offset] = x;
                this.positions[offset+1] = y1;
                this.positions[offset+2] = z1;
                
                this.vertexColors[offset] = r1;
                this.vertexColors[offset+1] = g1;
                this.vertexColors[offset+2] = b1;
                
                offset += 3;
            }
        }

        const aPosition = this.gl.getAttribLocation(this.program, "aPosition");
        this.gl.bindBuffer(this.gl.ARRAY_BUFFER, this.positionBuffer);
        this.gl.bufferData(this.gl.ARRAY_BUFFER, this.positions.subarray(0, offset), this.gl.DYNAMIC_DRAW);
        this.gl.enableVertexAttribArray(aPosition);
        this.gl.vertexAttribPointer(aPosition, 3, this.gl.FLOAT, false, 0, 0);

        const aColor = this.gl.getAttribLocation(this.program, "aColor");
        this.gl.bindBuffer(this.gl.ARRAY_BUFFER, this.colorBuffer);
        this.gl.bufferData(this.gl.ARRAY_BUFFER, this.vertexColors.subarray(0, offset), this.gl.DYNAMIC_DRAW);
        this.gl.enableVertexAttribArray(aColor);
        this.gl.vertexAttribPointer(aColor, 3, this.gl.FLOAT, false, 0, 0);

        // Draw as triangle strip. Note: requires primitive restart or individual strips.
        // For simplicity, we can draw it as lines in this fallback.
        this.gl.drawArrays(this.gl.LINES, 0, offset / 3);
    }
}
