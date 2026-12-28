-- 逐字节异或，结果为 1 字节。
-- frame：二进制安全的 Lua 字符串；params：参数表（本算法无参数）。
return function(frame, params)
    local value = 0
    for index = 1, #frame do
        value = value ~ string.byte(frame, index)
    end
    return string.char(value & 0xFF)
end
