int scan_text(const char *text, const char *format, ...);

int f(const char *text)
{
  char word[8] = "";
  scan_text(text, "%7s", word);
  return word[1];
}
