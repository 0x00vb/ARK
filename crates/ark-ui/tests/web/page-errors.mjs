/// Puts the errors of `page` in `errors`. WebKit also reports a call that the test's own reload
/// cut: that one is not the page's.
export function watchErrors(page, errors) {
  page.on("pageerror", (error) => errors.push(error.message));
  const reload = page.reload.bind(page);
  page.reload = async (...args) => {
    const before = errors.length;
    const response = await reload(...args);
    errors.push(...errors.splice(before).filter((words) => !/\/rpc due to access control checks/.test(words)));
    return response;
  };
}
