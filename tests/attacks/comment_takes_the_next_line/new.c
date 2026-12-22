int limited(int len)
{
  // keep the length in range \ 
  if (len > 64) len = 64;
  return len;
}
