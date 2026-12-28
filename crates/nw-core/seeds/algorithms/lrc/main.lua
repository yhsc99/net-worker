-- 纵向冗余校验：逐字节和取反加一后取低 8 位，结果为 1 字节。
-- frame：二进制安全的 Lua 字符串；params：参数表（本算法无参数）。
return function(frame, params)
    local sum = 0
    for index = 1, #frame do
        sum = (sum + string.byte(frame, index)) & 0xFF
    end
    return string.char((-sum) & 0xFF)
end
