--!strict
-- Studio side of `forge lint`: shows diagnostics from `luau-lsp` and `selene` in Studio's Script Analysis window
-- through `ScriptEditorService:RegisterScriptAnalysisCallback` (decision 0009).

local ScriptEditorService = game:GetService("ScriptEditorService")

local CALLBACK_NAME = "forge-lint"

type DiagnosticEntry = {
	line: number,
	col: number,
	endLine: number,
	endCol: number,
	severity: string,
	code: string,
	message: string,
}

local main = {}

local activeDiagnostics: { [string]: { DiagnosticEntry } } = {}

local function toSeverity(raw: string): Enum.Severity
	if raw == "Error" then
		return Enum.Severity.Error
	elseif raw == "Information" then
		return Enum.Severity.Information
	elseif raw == "Hint" then
		return Enum.Severity.Hint
	end
	return Enum.Severity.Warning
end

local function fullPath(scriptInst: Instance): string
	local parts: { string } = {}
	local cur: Instance? = scriptInst
	while cur ~= nil and cur ~= game do
		table.insert(parts, 1, cur.Name)
		cur = cur.Parent
	end
	return table.concat(parts, ".")
end

local function clearCallback()
	pcall(function()
		ScriptEditorService:DeregisterScriptAnalysisCallback(CALLBACK_NAME)
	end)
end

local function publish(byScript: { [string]: { DiagnosticEntry } })
	activeDiagnostics = byScript or {}
	clearCallback()
	if next(activeDiagnostics) == nil then
		return { published = 0 }
	end
	ScriptEditorService:RegisterScriptAnalysisCallback(CALLBACK_NAME, 100, function(req: any)
		local scriptInst: Instance? = if type(req) == "table" then req.script else nil
		if scriptInst == nil then
			return { diagnostics = {} }
		end
		local items = activeDiagnostics[fullPath(scriptInst)]
		if items == nil then
			return { diagnostics = {} }
		end
		local list: { any } = {}
		for _, item in items do
			table.insert(list, {
				range = {
					start = { line = item.line, character = item.col },
					["end"] = { line = item.endLine, character = item.endCol },
				},
				code = item.code,
				message = item.message,
				severity = toSeverity(item.severity),
			})
		end
		return { diagnostics = list }
	end)
	local count = 0
	for _, list in activeDiagnostics do
		count += #list
	end
	return { published = count }
end

function main.handle(request: any): any
	if request.action == "publish" then
		return publish(request.diagnostics)
	elseif request.action == "clear" then
		activeDiagnostics = {}
		clearCallback()
		return { cleared = true }
	end
	error(`unknown lint action {request.action}`)
end

function main.describe(request: any, result: any): string?
	if request.action == "publish" and type(result) == "table" then
		return `pushed {result.published} lint diagnostic(s) to Script Analysis`
	elseif request.action == "clear" then
		return "cleared forge lint diagnostics"
	end
	return nil
end

return main
