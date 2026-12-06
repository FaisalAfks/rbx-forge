--!strict
-- Studio side of `forge debug`: manages breakpoints, pause/resume/stepping, stack traces, variable inspection,
-- and expression evaluation via `ScriptDebuggerService` (decision 0009).

local ScriptDebuggerService = game:GetService("ScriptDebuggerService")

local main = {}

local hooked = false
local currentStop: { [string]: any }? = nil
local pendingResume: Enum.DebuggerResumeType? = nil
local waiters: { thread } = {}

local function resolveScript(path: { string }): LuaSourceContainer
	if #path == 0 then
		error("empty script path")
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
	if not cur:IsA("LuaSourceContainer") then
		error(`{table.concat(path, ".")} is a {cur.ClassName}, not a script`)
	end
	return cur :: LuaSourceContainer
end

local function wakeWaiters()
	local copy = waiters
	waiters = {}
	for _, thread in copy do
		if coroutine.status(thread) == "suspended" then
			task.spawn(thread)
		end
	end
end

local function ensureHook()
	if hooked then
		return
	end
	hooked = true
	ScriptDebuggerService.OnStopped = function(stopped: { [string]: any }): { [string]: any }
		currentStop = stopped
		pendingResume = nil
		wakeWaiters()
		while pendingResume == nil do
			task.wait(0.05)
		end
		local chosen = pendingResume :: Enum.DebuggerResumeType
		currentStop = nil
		pendingResume = nil
		return { resumeType = chosen }
	end
end

local function stopSnapshot(stopped: { [string]: any }): { [string]: any }
	local threads = ScriptDebuggerService:GetThreads()
	local tid: number? = if type(stopped.threadId) == "number" then stopped.threadId else nil
	local stack = if tid ~= nil then ScriptDebuggerService:GetStackTrace(tid, 0) else nil
	local vars: any = nil
	if type(stack) == "table" and type(stack.frames) == "table" and stack.frames[1] ~= nil then
		local fid = stack.frames[1].frameId
		if type(fid) == "number" then
			vars = ScriptDebuggerService:GetRootVariables(fid)
		end
	end
	return {
		stopped = stopped,
		threads = threads,
		stack = stack,
		variables = vars,
	}
end

local function waitStop(timeoutMs: number): { [string]: any }
	ensureHook()
	if currentStop ~= nil then
		return stopSnapshot(currentStop :: { [string]: any })
	end
	local selfThread = coroutine.running()
	table.insert(waiters, selfThread)
	local deadline = os.clock() + (timeoutMs / 1000)
	while currentStop == nil do
		if os.clock() >= deadline then
			for i, t in waiters do
				if t == selfThread then
					table.remove(waiters, i)
					break
				end
			end
			error(`timed out waiting for debugger stop after {timeoutMs} ms`)
		end
		task.wait(0.05)
	end
	return stopSnapshot(currentStop :: { [string]: any })
end

function main.handle(request: any): any
	local action = request.action
	if action == "break" then
		ensureHook()
		local scriptInst = resolveScript(request.path)
		return ScriptDebuggerService:AddBreakpoint(scriptInst, {
			line = request.line,
			condition = request.condition,
			logMessage = request.logMessage,
			enabled = true,
		})
	elseif action == "unbreak" then
		local scriptInst = resolveScript(request.path)
		return {
			removed = ScriptDebuggerService:RemoveBreakpoint(scriptInst, request.line),
		}
	elseif action == "clear" then
		ScriptDebuggerService:ClearBreakpoints()
		return { cleared = true }
	elseif action == "exceptions" then
		local modeName: string = request.mode
		local mode = Enum.DebugBreakModeType:FromName(modeName)
		if mode == nil then
			error(`unknown DebugBreakModeType {modeName}`)
		end
		ScriptDebuggerService:SetExceptionBreakMode(mode)
		return { mode = mode.Name }
	elseif action == "wait" then
		return waitStop(request.timeoutMs or 60000)
	elseif action == "threads" then
		return { threads = ScriptDebuggerService:GetThreads() }
	elseif action == "stack" then
		return ScriptDebuggerService:GetStackTrace(request.threadId, request.startFrame)
	elseif action == "vars" then
		if request.variablesReference ~= nil then
			return { variables = ScriptDebuggerService:GetVariables(request.variablesReference) }
		end
		return { variables = ScriptDebuggerService:GetRootVariables(request.frameId) }
	elseif action == "eval" then
		return ScriptDebuggerService:Evaluate(request.expression, request.frameId)
	elseif action == "pause" then
		ensureHook()
		ScriptDebuggerService:Pause()
		return { paused = true }
	elseif action == "resume" then
		local name: string = request.resumeType or "Resume"
		local resumeEnum = Enum.DebuggerResumeType:FromName(name)
		if resumeEnum == nil then
			error(`unknown DebuggerResumeType {name}`)
		end
		if currentStop == nil then
			error("debugger isn't currently stopped")
		end
		pendingResume = resumeEnum
		return { resumed = resumeEnum.Name }
	end
	error(`unknown debug action {action}`)
end

function main.describe(request: any): string?
	local action = request.action
	if action == "break" and type(request.path) == "table" then
		return `breakpoint at {table.concat(request.path, ".")}:{request.line}`
	elseif action == "clear" then
		return "cleared breakpoints"
	elseif action == "resume" then
		return `debugger {request.resumeType or "Resume"}`
	end
	return nil
end

return main
