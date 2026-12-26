local key, scratch = KEYS[1], KEYS[2]
local mode, expected, kind, ttl = ARGV[1], ARGV[2], ARGV[3], tonumber(ARGV[4])
local current = redis.call('TYPE', key).ok
local expires = -1
if mode == 'create' then
    if current ~= 'none' then return 'exists' end
else
    if current == 'none' then return 'stale' end
    expires = redis.call('PEXPIRETIME', key)
    if expires > 8640000000000000 then return 'stale' end
    local counts = {string='STRLEN', list='LLEN', hash='HLEN', set='SCARD', zset='ZCARD', stream='XLEN'}
    local length = counts[current]
    local max = tonumber(ARGV[5])
    if not length or redis.call(length, key) > (current == 'string' and max or tonumber(ARGV[6]))
        or redis.call('MEMORY','USAGE',key,'SAMPLES',0) > max then return 'stale' end
    if redis.sha1hex(redis.call('DUMP', key)) .. ':' .. string.format('%.0f', expires) ~= expected then return 'stale' end
    if current ~= kind or current == 'stream' then return 'stale' end
end
if redis.call('EXISTS', scratch) ~= 0 then return 'failed' end
-- Check cleanup permission before staging anything. The original key stays intact until RENAME.
if not redis.acl_check_cmd('UNLINK', scratch) then return 'denied' end
local commands = {list='RPUSH', hash='HSET', set='SADD', zset='ZADD', stream='XADD'}
local result = redis.pcall(commands[kind], scratch, unpack(ARGV,7))
if type(result) == 'table' and result.err then redis.call('UNLINK', scratch); return 'failed' end
if mode == 'replace' and kind == 'hash' then
    local fields = {}
    for i=7,#ARGV,2 do table.insert(fields, ARGV[i]) end
    local deadlines = redis.pcall('HPEXPIRETIME', key, 'FIELDS', #fields, unpack(fields))
    if deadlines.err then
        redis.call('UNLINK', scratch); return 'failed'
    end
    for i, deadline in ipairs(deadlines) do
        if deadline >= 0 then
            result = redis.pcall('HPEXPIREAT', scratch, deadline, 'FIELDS', 1, fields[i])
            if result.err then redis.call('UNLINK', scratch); return 'failed' end
        end
    end
end
if ttl > 0 then
    result = redis.pcall('EXPIRE', scratch, ttl)
elseif ttl == -2 and expires > 0 then
    result = redis.pcall('PEXPIREAT', scratch, expires)
end
if type(result) == 'table' and result.err then redis.call('UNLINK', scratch); return 'failed' end
if redis.call('EXISTS', scratch) == 0 then return 'stale' end
local usage = redis.pcall('MEMORY','USAGE',scratch,'SAMPLES',0)
if type(usage) ~= 'number' then redis.call('UNLINK', scratch); return 'denied' end
if usage > tonumber(ARGV[5]) then
    redis.call('UNLINK', scratch); return 'limit'
end
result = redis.pcall('RENAME', scratch, key)
if type(result) == 'table' and result.err then redis.call('UNLINK', scratch); return 'denied' end
return 'ok'
