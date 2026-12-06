--!strict
-- Studio side of `forge assets`: read-only scan of every saved asset-bearing property and attribute across the
-- place's editable services (decision 0009).

local ReflectionService = game:GetService("ReflectionService")

local main = {}

local SERVICES = {
	"Workspace",
	"ReplicatedFirst",
	"ReplicatedStorage",
	"ServerScriptService",
	"ServerStorage",
	"StarterGui",
	"StarterPack",
	"StarterPlayer",
	"Lighting",
	"SoundService",
	"MaterialService",
	"TextChatService",
}

local cachedProps: { [string]: { string } } = {}

local function assetPropertiesFor(className: string): { string }
	if cachedProps[className] ~= nil then
		return cachedProps[className]
	end
	local names: { string } = {}
	local ok, props = pcall(function()
		return ReflectionService:GetPropertiesOfClass(className)
	end)
	if ok and type(props) == "table" then
		for _, prop in props do
			local ser = prop.Serialization
			local perm = prop.Permits
			local ty = prop.Type
			if
				type(ser) == "table"
				and ser.CanSave
				and type(perm) == "table"
				and perm.Read ~= nil
				and type(ty) == "table"
			then
				local eng = ty.EngineType
				if eng == "Content" or eng == "ContentId" or eng == "Font" or eng == "string" then
					table.insert(names, prop.Name)
				end
			end
		end
	end
	cachedProps[className] = names
	return names
end

local function fullPath(inst: Instance): string
	local parts: { string } = {}
	local cur: Instance? = inst
	while cur ~= nil and cur ~= game do
		table.insert(parts, 1, cur.Name)
		cur = cur.Parent
	end
	return table.concat(parts, ".")
end

local function extractUri(raw: any): string?
	local s: string? = nil
	if typeof(raw) == "string" then
		s = raw
	elseif typeof(raw) == "Font" then
		s = (raw :: Font).Family
	elseif typeof(raw) == "Content" then
		s = (raw :: Content).Uri
	end
	if s == nil or s == "" then
		return nil
	end
	local lower = string.lower(s)
	if
		string.find(lower, "rbxassetid://", 1, true) ~= nil
		or string.find(lower, "rbxasset://", 1, true) ~= nil
		or string.find(lower, "roblox.com/asset", 1, true) ~= nil
	then
		return s
	end
	return nil
end

local function scanInstance(inst: Instance, out: { any }, seen: number): number
	local path = fullPath(inst)
	local className = inst.ClassName
	for _, propName in assetPropertiesFor(className) do
		local ok, val = pcall(function()
			return (inst :: any)[propName]
		end)
		if ok then
			local uri = extractUri(val)
			if uri ~= nil then
				table.insert(out, {
					path = path,
					class = className,
					property = propName,
					uri = uri,
				})
			end
		end
	end

	for attrName, attrVal in inst:GetAttributes() do
		local uri = extractUri(attrVal)
		if uri ~= nil then
			table.insert(out, {
				path = path,
				class = className,
				property = `Attribute:{attrName}`,
				uri = uri,
			})
		end
	end

	seen += 1
	if seen % 500 == 0 then
		task.wait()
	end
	for _, child in inst:GetChildren() do
		seen = scanInstance(child, out, seen)
	end
	return seen
end

function main.handle(request: any): any
	if request.action == "scan" then
		local out: { any } = {}
		local count = 0
		for _, svcName in SERVICES do
			local ok, rawSvc = pcall(game.FindService, game, svcName)
			local svc: Instance? = if ok then rawSvc else nil
			if svc ~= nil then
				count = scanInstance(svc :: Instance, out, count)
			end
		end
		return { references = out }
	end
	error(`unknown assets action {request.action}`)
end

function main.describe(request: any, result: any): string?
	if request.action == "scan" and type(result) == "table" and type(result.references) == "table" then
		return `scanned {#result.references} asset reference(s)`
	end
	return nil
end

return main
