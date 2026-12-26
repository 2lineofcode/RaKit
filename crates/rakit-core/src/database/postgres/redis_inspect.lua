local key = KEYS[1]
local kind = redis.call('TYPE', key).ok
if kind == 'none' then return {'missing', -2, '', {}} end
local expires = redis.call('PEXPIRETIME', key)
if expires > 8640000000000000 then return {kind, -1, '', {}} end
local lengths = {string='STRLEN', list='LLEN', hash='HLEN', set='SCARD', zset='ZCARD', stream='XLEN'}
local command = lengths[kind]
if not command then return {kind, expires, '', {}} end
local count = redis.call(command, key)
local max = tonumber(ARGV[1])
if count > (kind == 'string' and max or tonumber(ARGV[2]))
    or redis.call('MEMORY', 'USAGE', key, 'SAMPLES', 0) > max then
    return {kind, expires, '', {}}
end
local dump = redis.call('DUMP', key)
local revision = redis.sha1hex(dump) .. ':' .. string.format('%.0f', expires)
local rows = {}
if kind == 'string' then
    rows = {{redis.call('GET', key)}}
elseif kind == 'stream' then
    for _, entry in ipairs(redis.call('XRANGE', key, '-', '+')) do
        local row = {entry[1]}
        for _, value in ipairs(entry[2]) do table.insert(row, value) end
        table.insert(rows, row)
    end
else
    local command_args = {
        list={'LRANGE',key,0,-1}, hash={'HGETALL',key}, set={'SMEMBERS',key},
        zset={'ZRANGE',key,0,-1,'WITHSCORES'}
    }
    local flat = redis.call(unpack(command_args[kind]))
    if kind == 'hash' or kind == 'zset' then
        for i=1,#flat,2 do table.insert(rows, {flat[i], flat[i+1]}) end
    else
        for _, value in ipairs(flat) do table.insert(rows, {value}) end
    end
end
return {kind, expires, revision, rows}
