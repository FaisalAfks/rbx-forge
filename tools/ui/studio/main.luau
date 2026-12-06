--!strict
-- Studio side of `forge ui`: stages a ScreenGui or GuiObject inside a scaled screen frame with a backdrop, captures
-- Studio's viewport with CaptureService, reads cropped pixels through EditableImage, and cancels the recording so
-- nothing in the place or its undo history changes (decision 0016).

local AssetService = game:GetService("AssetService")
local CaptureService = game:GetService("CaptureService")
local ChangeHistoryService = game:GetService("ChangeHistoryService")
local RunService = game:GetService("RunService")
local StarterGui = game:GetService("StarterGui")

local main = {}

local B64 = table.create(64, 0)
do
	local alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
	for i = 1, 64 do
		B64[i - 1] = string.byte(alphabet, i)
	end
end

local function encodeBase64(buf: buffer): string
	local len = buffer.len(buf)
	if len == 0 then
		return ""
	end
	local outLen = math.ceil(len / 3) * 4
	local out = buffer.create(outLen)
	local oi = 0
	local i = 0
	while i + 2 < len do
		local a = buffer.readu8(buf, i)
		local b = buffer.readu8(buf, i + 1)
		local c = buffer.readu8(buf, i + 2)
		local n = bit32.bor(bit32.lshift(a, 16), bit32.lshift(b, 8), c)
		buffer.writeu8(out, oi, B64[bit32.rshift(n, 18)])
		buffer.writeu8(out, oi + 1, B64[bit32.band(bit32.rshift(n, 12), 63)])
		buffer.writeu8(out, oi + 2, B64[bit32.band(bit32.rshift(n, 6), 63)])
		buffer.writeu8(out, oi + 3, B64[bit32.band(n, 63)])
		oi += 4
		i += 3
	end
	local rem = len - i
	if rem == 1 then
		local a = buffer.readu8(buf, i)
		buffer.writeu8(out, oi, B64[bit32.rshift(a, 2)])
		buffer.writeu8(out, oi + 1, B64[bit32.lshift(bit32.band(a, 3), 4)])
		buffer.writeu8(out, oi + 2, 61)
		buffer.writeu8(out, oi + 3, 61)
	elseif rem == 2 then
		local a = buffer.readu8(buf, i)
		local b = buffer.readu8(buf, i + 1)
		local n = bit32.bor(bit32.lshift(a, 8), b)
		buffer.writeu8(out, oi, B64[bit32.rshift(n, 10)])
		buffer.writeu8(out, oi + 1, B64[bit32.band(bit32.rshift(n, 4), 63)])
		buffer.writeu8(out, oi + 2, B64[bit32.lshift(bit32.band(n, 15), 2)])
		buffer.writeu8(out, oi + 3, 61)
	end
	return buffer.tostring(out)
end

local function resolveTarget(path: { string }): Instance
	if #path == 0 then
		error("empty UI path")
	end
	local ok, rawService = pcall(game.FindService, game, path[1])
	local service: Instance? = if ok then rawService else nil
	if not ok or service == nil then
		error(`{path[1]} isn't a service in this place`)
	end
	local cur: Instance = service :: Instance
	for i = 2, #path do
		local nextInst = cur:FindFirstChild(path[i])
		if nextInst == nil then
			error(`{table.concat(path, ".", 1, i)} isn't in Studio`)
		end
		cur = nextInst
	end
	return cur
end

local function stageClone(target: Instance, screen: Frame)
	if target:IsA("ScreenGui") then
		for _, child in target:GetChildren() do
			local clone = child:Clone()
			clone.Parent = screen
		end
		return
	end
	if target:IsA("GuiObject") then
		local clone = target:Clone()
		clone.Parent = screen
		return
	end
	error(`{target:GetFullName()} is a {target.ClassName}, expected a ScreenGui or GuiObject`)
end

local function captureUri(timeoutSeconds: number): string
	local uri: string? = nil
	local thread = coroutine.running()
	local resumed = false
	CaptureService:CaptureScreenshot(function(captured: string)
		uri = captured
		if not resumed and coroutine.status(thread) == "suspended" then
			resumed = true
			task.spawn(thread)
		end
	end)
	local deadline = os.clock() + timeoutSeconds
	while uri == nil do
		if os.clock() >= deadline then
			resumed = true
			error(`CaptureScreenshot timed out after {timeoutSeconds} s`)
		end
		task.wait(0.05)
	end
	local u = uri
	if u == nil then
		error("CaptureScreenshot returned nil")
	end
	return u
end

local function takeShot(request: any): { width: number, height: number, rgba: string }
	local target = resolveTarget(request.path)
	local width: number = request.width
	local height: number = request.height
	local rgb: { number } = request.backdrop
	local timeoutMs: number = request.timeoutMs or 10000

	local camera = workspace.CurrentCamera
	if camera == nil then
		error("place has no CurrentCamera to measure the viewport")
	end
	local vp = camera.ViewportSize
	if vp.X < 2 or vp.Y < 2 then
		error(`Studio viewport is too small to capture ({vp.X}x{vp.Y})`)
	end

	local recording = ChangeHistoryService:TryBeginRecording("forge ui shot")
	if recording == nil then
		error("Studio is in the middle of another change (or a playtest): try again")
	end

	local editable: EditableImage? = nil
	local result: { any } = {
		pcall(function(): any
			local stage = Instance.new("ScreenGui")
			stage.Name = "forge ui stage (removed after capture)"
			stage.DisplayOrder = 2147483647
			stage.IgnoreGuiInset = true
			stage.ResetOnSpawn = false
			stage.Archivable = false

			local backdrop = Instance.new("Frame")
			backdrop.Name = "Backdrop"
			backdrop.BorderSizePixel = 0
			backdrop.Size = UDim2.fromScale(1, 1)
			backdrop.BackgroundColor3 = Color3.new(rgb[1], rgb[2], rgb[3])
			backdrop.ZIndex = 1
			backdrop.Parent = stage

			local screen = Instance.new("Frame")
			screen.Name = "Screen"
			screen.BorderSizePixel = 0
			screen.BackgroundColor3 = Color3.new(rgb[1], rgb[2], rgb[3])
			screen.AnchorPoint = Vector2.new(0.5, 0.5)
			screen.Position = UDim2.fromScale(0.5, 0.5)
			screen.Size = UDim2.fromOffset(width, height)
			screen.ClipsDescendants = true
			screen.ZIndex = 2
			screen.Parent = stage

			local uiScale = Instance.new("UIScale")
			uiScale.Scale = math.min(vp.X / width, vp.Y / height, 1)
			uiScale.Parent = screen

			stageClone(target, screen)
			stage.Parent = StarterGui

			-- Two frames let layout, UIListLayout, and UIScale settle before capture.
			RunService.RenderStepped:Wait()
			RunService.RenderStepped:Wait()

			local absPos = screen.AbsolutePosition
			local absSize = screen.AbsoluteSize
			local uri = captureUri(timeoutMs / 1000)

			local img = AssetService:CreateEditableImageAsync(Content.fromUri(uri))
			editable = img
			local imgSize = img.Size
			local sx = imgSize.X / vp.X
			local sy = imgSize.Y / vp.Y

			local x0 = math.clamp(math.floor(absPos.X * sx + 0.5), 0, imgSize.X - 1)
			local y0 = math.clamp(math.floor(absPos.Y * sy + 0.5), 0, imgSize.Y - 1)
			local cw = math.clamp(math.floor(absSize.X * sx + 0.5), 1, imgSize.X - x0)
			local ch = math.clamp(math.floor(absSize.Y * sy + 0.5), 1, imgSize.Y - y0)

			local pixels = img:ReadPixelsBuffer(Vector2.new(x0, y0), Vector2.new(cw, ch))
			return {
				width = cw,
				height = ch,
				rgba = encodeBase64(pixels),
			}
		end),
	}

	if editable ~= nil then
		editable:Destroy()
	end
	ChangeHistoryService:FinishRecording(recording, Enum.FinishRecordingOperation.Cancel)

	if not result[1] then
		error(result[2], 0)
	end
	return result[2] :: { width: number, height: number, rgba: string }
end

function main.handle(request: any): any
	if request.action == "shot" then
		return takeShot(request)
	end
	error(`unknown ui action {request.action}`)
end

function main.describe(request: any, result: any): string?
	if request.action == "shot" and type(result) == "table" then
		return `captured {table.concat(request.path, ".")} ({result.width}x{result.height})`
	end
	return nil
end

return main
