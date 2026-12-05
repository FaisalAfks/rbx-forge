--!strict
-- Studio side of `forge build`: reads ReflectionService classes, properties and enums so offline builds can stay up
-- to date with the running Studio (decision 0017). Read-only.

local ReflectionService = game:GetService("ReflectionService")

local main = {}

local function className(c: any): string
	return if type(c) == "table" then c.Name else tostring(c)
end

local function superclassName(c: any): string?
	if type(c) == "table" then
		return c.Superclass
	end
	return nil
end

local function propEngine(p: any): string?
	local t = p.Type
	if type(t) ~= "table" then
		return nil
	end
	return t.EngineType
end

local function propEnum(p: any): string?
	local t = p.Type
	if type(t) ~= "table" then
		return nil
	end
	return t.EnumType
end

local function dumpApi(): any
	local classes: { [string]: any } = {}
	for _, entry in ReflectionService:GetClasses() :: { any } do
		local name = className(entry)
		local props: { [string]: any } = {}
		local ok, listed = pcall(function()
			return ReflectionService:GetPropertiesOfClass(name)
		end)
		if ok and type(listed) == "table" then
			for _, prop in listed do
				local perm = prop.Permits
				local ser = prop.Serialization
				if
					type(perm) == "table"
					and type(ser) == "table"
					and ser.CanSave
					and perm.Read ~= nil
					and not (type(prop.Display) == "table" and prop.Display.DeprecationMessage ~= nil)
				then
					local engine = propEngine(prop)
					if engine ~= nil then
						local info: { [string]: any } = {
							engine = engine,
						}
						local enumType = propEnum(prop)
						if enumType ~= nil then
							info.enum = enumType
						end
						props[prop.Name] = info
					end
				end
			end
		end
		classes[name] = {
			superclass = superclassName(entry),
			properties = props,
		}
	end

	local enums: { [string]: { [string]: number } } = {}
	for _, enumObj in Enum:GetEnums() do
		local items: { [string]: number } = {}
		for _, item in enumObj:GetEnumItems() do
			items[item.Name] = item.Value
		end
		enums[tostring(enumObj)] = items
	end

	return {
		classes = classes,
		enums = enums,
	}
end

function main.handle(request: any): any
	if request.action == "api" then
		return dumpApi()
	end
	error(`unknown build action {request.action}`)
end

function main.describe(request: any): string?
	if request.action == "api" then
		return "exported Studio reflection API"
	end
	return nil
end

return main
